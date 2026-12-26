// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Async Linux Secret Service backend executing on MotlySCL's compact 1-worker Tokio runtime.
//!
//! Replaces `zbus-secret-service-keyring-store` (which pulled `zbus/async-io` and ran
//! `zbus::blocking` -> `zbus::utils::block_on`, spawning a permanent multi-thread Tokio
//! runtime sized to `num_cpus`) while preserving attribute and label parity with
//! credentials stored by earlier MotlySCL releases:
//! - Attributes: `service = "org.motlysuana.MotlySCL"`, `username = <slot>`
//! - Label: `keyring:<slot>@org.motlysuana.MotlySCL`
//! - Content type: `application/octet-stream`
//! - Transport encryption: DH (`EncryptionType::Dh`)
//! - On logout/reset deletion, all matching `(service, username)` items for this app are
//!   removed so stale duplicates can never linger in the user's keyring.

use std::collections::HashMap;
use std::error::Error as StdError;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use secret_service::{EncryptionType, Item, SecretService};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, MutexGuard};

pub(crate) const SECRET_SERVICE_APP: &str = "org.motlysuana.MotlySCL";
const SECRET_CONTENT_TYPE: &str = "application/octet-stream";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

static TOKIO_HANDLE: OnceLock<Handle> = OnceLock::new();
static SECRET_SERVICE_CACHE: OnceLock<Mutex<Option<SecretService<'static>>>> = OnceLock::new();
static RELEASE_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Registers MotlySCL's compact 1-worker Tokio runtime handle before startup config loading
/// so main-thread Secret Service D-Bus operations reuse it without spawning extra runtimes.
pub fn register_tokio_handle(handle: Handle) {
    let _ = TOKIO_HANDLE.set(handle);
}

/// Drops any cached `SecretService` D-Bus connection without blocking the caller.
/// Enters the registered Tokio runtime context so `zbus` proxy/task teardown always sees
/// a live reactor. If an operation is in flight, bumping `RELEASE_EPOCH` triggers an
/// immediate drop via [`CacheReleaseGuard`] when the operation completes or unwinds.
pub fn release_cached_store() {
    RELEASE_EPOCH.fetch_add(1, Ordering::SeqCst);
    if let Some(cell) = SECRET_SERVICE_CACHE.get() {
        if let Ok(mut guard) = cell.try_lock() {
            let _enter = TOKIO_HANDLE.get().map(Handle::enter);
            let _ = guard.take();
        }
    }
}

pub(crate) fn build_item_attributes(slot: &str) -> HashMap<&str, &str> {
    let mut attrs = HashMap::with_capacity(2);
    attrs.insert("service", SECRET_SERVICE_APP);
    attrs.insert("username", slot);
    attrs
}

pub(crate) fn build_item_label(slot: &str) -> String {
    format!("keyring:{slot}@{SECRET_SERVICE_APP}")
}

fn should_drop_after_epoch(start_epoch: u64, current_epoch: u64) -> bool {
    current_epoch != start_epoch
}

fn is_retryable_dbus_message(msg: &str) -> bool {
    msg.contains("UnknownObject")
        || msg.contains("Disconnected")
        || msg.contains("NoReply")
        || msg.contains("ServiceUnknown")
}

/// Walks the `std::error::Error::source()` chain to detect underlying transport I/O errors
/// (including `zbus`'s `Arc<std::io::Error>` wrappers inside `InputOutput` and `Connection`).
fn has_io_error_in_source_chain(err: &dyn StdError) -> bool {
    let mut cur = err.source();
    while let Some(src) = cur {
        if src.is::<std::io::Error>() || src.is::<Arc<std::io::Error>>() {
            return true;
        }
        cur = src.source();
    }
    false
}

/// Returns `true` strictly for transport or vanished-daemon/session errors where dropping a
/// reused cached D-Bus connection and reconnecting once is safe. Never retries authorization,
/// lock, prompt dismissal, or application-level errors.
fn is_retryable_cached_error(err: &secret_service::Error) -> bool {
    match err {
        secret_service::Error::PromptDisconnected => true,
        secret_service::Error::Zbus(_) | secret_service::Error::ZbusFdo(_) => {
            has_io_error_in_source_chain(err) || is_retryable_dbus_message(&err.to_string())
        }
        _ => false,
    }
}

/// Executes an async Secret Service operation safely from any calling thread:
/// - Plain OS threads (startup/UI/logout/reset): runs directly on the registered 1-worker
///   Tokio handle with `can_cache = true` (zero extra threads or runtimes).
/// - Inside any Tokio context (blocking pool, async worker, `LocalSet`, or `current_thread`):
///   runs on a scoped OS thread with a short-lived `current_thread` runtime and
///   `can_cache = false`, preventing both reentrancy panics and `worker_threads(1)`
///   `block_in_place` deadlocks when blocking threads are saturated.
/// - Unregistered handle fallback: runs on an ephemeral `current_thread` runtime with
///   `can_cache = false` and drops immediately on return.
fn run_async_with_handle<M, F, T>(handle: Option<&Handle>, make_fut: M) -> Result<(T, bool), String>
where
    M: FnOnce(bool) -> F + Send,
    F: Future<Output = T> + Send,
    T: Send,
{
    if Handle::try_current().is_err() {
        if let Some(rt_handle) = handle {
            return Ok((rt_handle.block_on(make_fut(true)), true));
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| {
                format!("Could not initialize temporary Tokio runtime for Secret Service: {e}")
            })?;
        return Ok((rt.block_on(make_fut(false)), false));
    }

    std::thread::scope(|scope| {
        let join = std::thread::Builder::new()
            .name("motly-ss-bridge".to_string())
            .spawn_scoped(scope, move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| {
                        format!(
                            "Could not initialize temporary Tokio runtime for Secret Service: {e}"
                        )
                    })?;
                Ok((rt.block_on(make_fut(false)), false))
            })
            .map_err(|e| format!("Could not spawn Secret Service bridge thread: {e}"))?;
        join.join()
            .map_err(|_| "Secret Service async bridge thread panicked".to_string())?
    })
}

enum SecretOp<'s> {
    Store { slot: &'s str, value: &'s str },
    Load { slot: &'s str },
    Delete { slot: &'s str },
}

enum SecretOpOutput {
    Unit,
    Secret(String),
}

enum OpError {
    Connect(String),
    Service(secret_service::Error),
    Logical(String),
}

/// Panic- and cancellation-safe guard ensuring a cached `SecretService` connection is dropped
/// whenever `release_cached_store()` bumped `RELEASE_EPOCH` while an operation was in flight.
struct CacheReleaseGuard<'a> {
    cell: &'a Mutex<Option<SecretService<'static>>>,
    guard: Option<MutexGuard<'a, Option<SecretService<'static>>>>,
    start_epoch: u64,
}

impl CacheReleaseGuard<'_> {
    fn service_mut(&mut self) -> &mut Option<SecretService<'static>> {
        self.guard
            .as_mut()
            .expect("CacheReleaseGuard holds MutexGuard until drop")
    }
}

impl Drop for CacheReleaseGuard<'_> {
    fn drop(&mut self) {
        if let Some(mut guard) = self.guard.take() {
            if should_drop_after_epoch(self.start_epoch, RELEASE_EPOCH.load(Ordering::SeqCst)) {
                let _ = guard.take();
            }
            drop(guard);
        }
        // Re-check after releasing the mutex to close the preemption window where
        // `release_cached_store()` bumped `RELEASE_EPOCH` and failed `try_lock()` right
        // before `drop(guard)`.
        if should_drop_after_epoch(self.start_epoch, RELEASE_EPOCH.load(Ordering::SeqCst)) {
            if let Ok(mut guard) = self.cell.try_lock() {
                let _ = guard.take();
            }
        }
    }
}

async fn connect_fresh() -> Result<SecretService<'static>, String> {
    tokio::time::timeout(CONNECT_TIMEOUT, SecretService::connect(EncryptionType::Dh))
        .await
        .map_err(|_| "Secret Service connection timed out".to_string())?
        .map_err(|e| format!("Secret Service unavailable: {e}"))
}

async fn find_matching_items<'a>(
    ss: &'a SecretService<'static>,
    slot: &str,
) -> Result<Vec<Item<'a>>, secret_service::Error> {
    let search = ss.search_items(build_item_attributes(slot)).await?;
    if !search.locked.is_empty() {
        let locked_refs: Vec<&Item<'_>> = search.locked.iter().collect();
        ss.unlock_all(&locked_refs).await?;
    }
    let mut items = Vec::with_capacity(search.unlocked.len() + search.locked.len());
    items.extend(search.unlocked);
    items.extend(search.locked);
    Ok(items)
}

async fn execute_op(
    ss: &SecretService<'static>,
    op: &SecretOp<'_>,
) -> Result<SecretOpOutput, OpError> {
    match op {
        SecretOp::Store { slot, value } => {
            let items = find_matching_items(ss, slot)
                .await
                .map_err(OpError::Service)?;
            match items.len() {
                1 => {
                    items[0]
                        .set_secret(value.as_bytes(), SECRET_CONTENT_TYPE)
                        .await
                        .map_err(OpError::Service)?;
                    Ok(SecretOpOutput::Unit)
                }
                0 => {
                    let col = ss
                        .get_default_collection()
                        .await
                        .map_err(OpError::Service)?;
                    if col.is_locked().await.map_err(OpError::Service)? {
                        col.unlock().await.map_err(OpError::Service)?;
                    }
                    let label = build_item_label(slot);
                    col.create_item(
                        &label,
                        build_item_attributes(slot),
                        value.as_bytes(),
                        true,
                        SECRET_CONTENT_TYPE,
                    )
                    .await
                    .map_err(OpError::Service)?;
                    Ok(SecretOpOutput::Unit)
                }
                _ => Err(OpError::Logical(format!(
                    "Ambiguous Secret Service entries for '{slot}'"
                ))),
            }
        }
        SecretOp::Load { slot } => {
            let items = find_matching_items(ss, slot)
                .await
                .map_err(OpError::Service)?;
            match items.len() {
                0 => Err(OpError::Logical(format!(
                    "Credential '{slot}' not found in Secret Service"
                ))),
                1 => {
                    let bytes = items[0].get_secret().await.map_err(OpError::Service)?;
                    let secret = String::from_utf8(bytes).map_err(|e| {
                        let mut invalid = e.into_bytes();
                        super::secrets::zeroize_bytes(&mut invalid);
                        OpError::Logical("Secret Service credential is not valid UTF-8".to_string())
                    })?;
                    Ok(SecretOpOutput::Secret(secret))
                }
                _ => Err(OpError::Logical(format!(
                    "Ambiguous Secret Service entries for '{slot}'"
                ))),
            }
        }
        SecretOp::Delete { slot } => {
            let items = find_matching_items(ss, slot)
                .await
                .map_err(OpError::Service)?;
            for item in items {
                item.delete().await.map_err(OpError::Service)?;
            }
            Ok(SecretOpOutput::Unit)
        }
    }
}

async fn run_with_service(can_cache: bool, op: SecretOp<'_>) -> Result<SecretOpOutput, OpError> {
    if !can_cache {
        let ss = connect_fresh().await.map_err(OpError::Connect)?;
        return execute_op(&ss, &op).await;
    }

    let cell = SECRET_SERVICE_CACHE.get_or_init(|| Mutex::new(None));
    let mut cache = CacheReleaseGuard {
        cell,
        guard: Some(cell.lock().await),
        start_epoch: RELEASE_EPOCH.load(Ordering::SeqCst),
    };

    let reused = cache.service_mut().is_some();
    if cache.service_mut().is_none() {
        *cache.service_mut() = Some(connect_fresh().await.map_err(OpError::Connect)?);
    }

    let mut res = execute_op(
        cache
            .service_mut()
            .as_ref()
            .expect("cached SecretService present"),
        &op,
    )
    .await;
    if reused {
        if let Err(OpError::Service(ref err)) = res {
            if is_retryable_cached_error(err) {
                *cache.service_mut() = None;
                *cache.service_mut() = Some(connect_fresh().await.map_err(OpError::Connect)?);
                res = execute_op(
                    cache
                        .service_mut()
                        .as_ref()
                        .expect("reconnected SecretService present"),
                    &op,
                )
                .await;
            }
        }
    }

    res
}

fn map_store_result(res: Result<SecretOpOutput, OpError>) -> Result<(), String> {
    match res {
        Ok(SecretOpOutput::Unit | SecretOpOutput::Secret(_)) => Ok(()),
        Err(OpError::Connect(msg) | OpError::Logical(msg)) => Err(msg),
        Err(OpError::Service(e)) => {
            Err(format!("Could not save credential to Secret Service: {e}"))
        }
    }
}

fn map_load_result(res: Result<SecretOpOutput, OpError>) -> Result<String, String> {
    match res {
        Ok(SecretOpOutput::Secret(secret)) => Ok(secret),
        Ok(SecretOpOutput::Unit) => Err("Secret Service load returned no secret".to_string()),
        Err(OpError::Connect(msg) | OpError::Logical(msg)) => Err(msg),
        Err(OpError::Service(e)) => Err(format!(
            "Could not read credential from Secret Service: {e}"
        )),
    }
}

fn map_delete_result(
    slot: &str,
    expect_secret_service: bool,
    res: Result<SecretOpOutput, OpError>,
) -> Result<(), String> {
    match res {
        Ok(SecretOpOutput::Unit | SecretOpOutput::Secret(_)) => Ok(()),
        Err(OpError::Connect(err)) => {
            // On minimal Linux setups without `org.freedesktop.secrets`, MotlySCL
            // falls back to `local:v1:` (`secrets.key`). Do not report a false reset
            // failure when no `secret-service:v1:` credential was ever stored.
            if expect_secret_service {
                Err(err)
            } else {
                Ok(())
            }
        }
        Err(OpError::Logical(msg)) => Err(msg),
        Err(OpError::Service(e)) => Err(format!(
            "Could not delete credential '{slot}' from Secret Service: {e}"
        )),
    }
}

#[cfg(not(test))]
pub(crate) fn store(slot: &str, value: &str) -> Result<(), String> {
    let (res, _) = run_async_with_handle(TOKIO_HANDLE.get(), |can_cache| {
        run_with_service(can_cache, SecretOp::Store { slot, value })
    })?;
    map_store_result(res)
}

#[cfg(not(test))]
pub(crate) fn load(slot: &str) -> Result<String, String> {
    let (res, _) = run_async_with_handle(TOKIO_HANDLE.get(), |can_cache| {
        run_with_service(can_cache, SecretOp::Load { slot })
    })?;
    map_load_result(res)
}

#[cfg(not(test))]
pub(crate) fn delete(slot: &str, expect_secret_service: bool) -> Result<(), String> {
    let run_res = run_async_with_handle(TOKIO_HANDLE.get(), |can_cache| {
        run_with_service(can_cache, SecretOp::Delete { slot })
    });
    release_cached_store();
    let (res, _) = run_res?;
    map_delete_result(slot, expect_secret_service, res)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>(_: &T) {}

    #[test]
    fn secret_service_futures_are_send_and_error_mappers_preserve_semantics() {
        // Type-checks the real async Secret Service state machine and guarantees Send bounds
        // even though live unit tests do not connect to a host D-Bus keyring daemon.
        let store_fut = run_with_service(
            true,
            SecretOp::Store {
                slot: "oauth_token",
                value: "sample",
            },
        );
        let load_fut = run_with_service(
            true,
            SecretOp::Load {
                slot: "oauth_token",
            },
        );
        let delete_fut = run_with_service(
            false,
            SecretOp::Delete {
                slot: "oauth_token",
            },
        );
        assert_send(&store_fut);
        assert_send(&load_fut);
        assert_send(&delete_fut);

        assert!(map_store_result(Ok(SecretOpOutput::Unit)).is_ok());
        assert!(map_store_result(Err(OpError::Connect("down".into()))).is_err());
        assert!(map_store_result(Err(OpError::Logical("ambig".into()))).is_err());
        assert!(map_store_result(Err(OpError::Service(secret_service::Error::Locked))).is_err());

        assert_eq!(
            map_load_result(Ok(SecretOpOutput::Secret("tok".into()))).as_deref(),
            Ok("tok")
        );
        assert!(map_load_result(Ok(SecretOpOutput::Unit)).is_err());
        assert!(map_load_result(Err(OpError::Connect("down".into()))).is_err());
        assert!(map_load_result(Err(OpError::Service(secret_service::Error::NoResult))).is_err());

        // Absent daemon on delete is tolerated only when no secret-service slot was expected.
        assert!(
            map_delete_result("oauth_token", false, Err(OpError::Connect("none".into()))).is_ok()
        );
        assert!(
            map_delete_result("oauth_token", true, Err(OpError::Connect("none".into()))).is_err()
        );
        assert!(
            map_delete_result("oauth_token", false, Err(OpError::Logical("bad".into()))).is_err()
        );
        assert!(map_delete_result(
            "oauth_token",
            false,
            Err(OpError::Service(secret_service::Error::Locked))
        )
        .is_err());
        assert!(map_delete_result("oauth_token", true, Ok(SecretOpOutput::Unit)).is_ok());
    }

    #[test]
    fn attributes_and_label_match_legacy_keyring_schema() {
        let attrs = build_item_attributes("oauth_token");
        assert_eq!(attrs.len(), 2);
        assert_eq!(
            attrs.get("service").copied(),
            Some("org.motlysuana.MotlySCL")
        );
        assert_eq!(attrs.get("username").copied(), Some("oauth_token"));
        assert_eq!(
            build_item_label("oauth_token"),
            "keyring:oauth_token@org.motlysuana.MotlySCL"
        );
        assert_eq!(SECRET_CONTENT_TYPE, "application/octet-stream");
    }

    #[test]
    fn retry_and_release_epoch_guards_behave_deterministically() {
        assert!(!should_drop_after_epoch(4, 4));
        assert!(should_drop_after_epoch(4, 5));
        assert!(is_retryable_cached_error(
            &secret_service::Error::PromptDisconnected
        ));
        assert!(!is_retryable_cached_error(&secret_service::Error::Locked));
        assert!(!is_retryable_cached_error(&secret_service::Error::NoResult));
        assert!(!is_retryable_cached_error(&secret_service::Error::Prompt));
        assert!(!is_retryable_cached_error(
            &secret_service::Error::Unavailable
        ));

        assert!(is_retryable_dbus_message(
            "org.freedesktop.DBus.Error.UnknownObject: No such object"
        ));
        assert!(is_retryable_dbus_message(
            "org.freedesktop.DBus.Error.Disconnected"
        ));
        assert!(!is_retryable_dbus_message(
            "org.freedesktop.DBus.Error.AccessDenied"
        ));
        assert!(!is_retryable_dbus_message(
            "org.freedesktop.DBus.Error.InvalidArgs"
        ));

        // Verify source-chain walker catches both direct io::Error and zbus's Arc<io::Error>.
        #[derive(Debug)]
        struct WrapArcIo(Arc<std::io::Error>);
        impl std::fmt::Display for WrapArcIo {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }
        impl StdError for WrapArcIo {
            fn source(&self) -> Option<&(dyn StdError + 'static)> {
                Some(&self.0)
            }
        }
        #[derive(Debug)]
        struct OuterWrap(WrapArcIo);
        impl std::fmt::Display for OuterWrap {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }
        impl StdError for OuterWrap {
            fn source(&self) -> Option<&(dyn StdError + 'static)> {
                Some(&self.0)
            }
        }
        let arc_io = OuterWrap(WrapArcIo(Arc::new(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "dbus disconnected",
        ))));
        assert!(has_io_error_in_source_chain(&arc_io));
        assert!(!has_io_error_in_source_chain(
            &secret_service::Error::Locked
        ));
    }

    #[test]
    fn run_async_handles_all_contexts_without_deadlock_or_global_poisoning() {
        // 1. Unregistered fallback on a plain OS thread -> ephemeral runtime (can_cache = false).
        let (val, used_reg) =
            run_async_with_handle(None, |can_cache| async move { (40usize + 2, can_cache) })
                .expect("unregistered plain thread call");
        assert_eq!(val, (42, false));
        assert!(!used_reg);

        // 2. Local 1-worker MultiThread runtime with tight 1-thread blocking pool (never poisons
        //    process-wide TOKIO_HANDLE).
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .expect("build test rt");
        let handle = rt.handle().clone();

        // 2a. Plain OS thread reuses the registered 1-worker runtime directly (can_cache = true).
        let ((v_main, main_cache), used_reg) = run_async_with_handle(
            Some(&handle),
            |can_cache| async move { (7usize, can_cache) },
        )
        .expect("registered main call");
        assert_eq!(v_main, 7);
        assert!(main_cache);
        assert!(used_reg);

        // 2b. Inside `spawn_blocking` -> scoped ephemeral runtime (can_cache = false), no deadlock.
        let h_blocking = handle.clone();
        let (v_blocking, blocking_cache) = rt
            .block_on(rt.spawn_blocking(move || {
                run_async_with_handle(
                    Some(&h_blocking),
                    |can_cache| async move { (9usize, can_cache) },
                )
                .unwrap()
                .0
            }))
            .expect("spawn_blocking join");
        assert_eq!(v_blocking, 9);
        assert!(!blocking_cache);

        // 2c. Inside the SOLE 1 async worker while the 1-thread blocking pool is saturated ->
        //     still completes immediately with zero deadlock!
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
        let blocker = rt.spawn_blocking(move || {
            let _ = started_tx.send(());
            let _ = rx.recv_timeout(Duration::from_secs(5));
        });
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let h_worker = handle.clone();
        let (v_worker, worker_cache) = rt
            .block_on(rt.spawn(async move {
                run_async_with_handle(
                    Some(&h_worker),
                    |can_cache| async move { (11usize, can_cache) },
                )
                .unwrap()
                .0
            }))
            .expect("worker spawn join");
        assert_eq!(v_worker, 11);
        assert!(!worker_cache);

        let _ = tx.send(());
        let _ = rt.block_on(blocker);

        // 2d. Inside a `current_thread` Tokio runtime (and LocalSet) -> zero panic!
        let cur_rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build current_thread rt");
        let h_cur = handle.clone();
        let (v_cur, cur_cache) = cur_rt.block_on(async move {
            run_async_with_handle(
                Some(&h_cur),
                |can_cache| async move { (13usize, can_cache) },
            )
            .unwrap()
            .0
        });
        assert_eq!(v_cur, 13);
        assert!(!cur_cache);

        release_cached_store();
    }
}

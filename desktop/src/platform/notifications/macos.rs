// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Lazy macOS `UNUserNotificationCenter` notification backend via `objc2-user-notifications`.
//!
//! Safety & leak-prevention invariants:
//! - Guards EVERY `UNUserNotificationCenter::currentNotificationCenter()` call with both
//!   `NSBundle::mainBundle().bundleIdentifier().is_some()` and `objc2::exception::catch(...)`
//!   so unbundled dev binaries (`cargo run`) and unit tests never crash with
//!   `NSInternalInconsistencyException`.
//! - Never requests notification permission on app launch — only lazily when the user enables
//!   the opt-in toggle or clicks Send Test.
//! - Uses a fixed notification identifier (`org.motlysuana.MotlySCL.now-playing`) and `sound = None`
//!   so each track atomically replaces the previous banner silently.
//! - Transient `64×64` PNG attachments are written with `0o600` to `std::env::temp_dir()`;
//!   macOS moves accepted files into its managed store, an RAII guard deletes any failed file
//!   immediately, and `clear()` purges delivered/pending notifications on disable or exit.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use block2::RcBlock;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::Bool;
use objc2_foundation::{ns_string, NSArray, NSBundle, NSError, NSString, NSURL};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationAttachment,
    UNNotificationRequest, UNUserNotificationCenter,
};

use super::TransientThumbnail;

const NOTIF_ID: &str = "org.motlysuana.MotlySCL.now-playing";

static AUTH_REQUESTED: AtomicBool = AtomicBool::new(false);
static HAS_APP_BUNDLE: OnceLock<bool> = OnceLock::new();
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub(super) struct PlatformState {
    delivery_lock: Mutex<()>,
}

struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn take_path(&mut self) -> Option<PathBuf> {
        self.path.take()
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            let _ = fs::remove_file(p);
        }
    }
}

fn has_app_bundle() -> bool {
    *HAS_APP_BUNDLE.get_or_init(|| {
        autoreleasepool(|_| {
            let bundle = NSBundle::mainBundle();
            bundle.bundleIdentifier().is_some()
        })
    })
}

fn with_notification_center(f: impl FnOnce(&UNUserNotificationCenter)) {
    if !has_app_bundle() {
        return;
    }
    autoreleasepool(|_| {
        let _ = objc2::exception::catch(AssertUnwindSafe(|| {
            let center = UNUserNotificationCenter::currentNotificationCenter();
            f(&center);
        }));
    });
}

pub(super) fn request_authorization_once() {
    if !has_app_bundle() {
        return;
    }
    if AUTH_REQUESTED.swap(true, Ordering::AcqRel) {
        return;
    }
    with_notification_center(|center| {
        let block = RcBlock::new(|_granted: Bool, _err: *mut NSError| {});
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert,
            &block,
        );
    });
}

fn build_temp_png_attachment(
    thumb: &TransientThumbnail,
) -> Option<(Retained<UNNotificationAttachment>, TempFileGuard)> {
    let mut png_bytes = Vec::with_capacity(8 * 1024);
    let encoder = PngEncoder::new(&mut png_bytes);
    encoder
        .write_image(
            &thumb.rgba,
            thumb.width,
            thumb.height,
            ExtendedColorType::Rgba8,
        )
        .ok()?;

    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("motly_notif_{}_{}.png", std::process::id(), seq));
    let guard = TempFileGuard::new(path.clone());
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .ok()?;
    file.write_all(&png_bytes).ok()?;
    drop(file);
    drop(png_bytes);

    let path_str = path.to_str()?;
    let ns_path = NSString::from_str(path_str);
    let url = NSURL::fileURLWithPath(&ns_path);
    // SAFETY: `options` is `None`; `url` is a valid file URL pointing to our newly written PNG.
    let attachment = unsafe {
        UNNotificationAttachment::attachmentWithIdentifier_URL_options_error(
            ns_string!("artwork"),
            &url,
            None,
        )
    }
    .ok()?;
    // Keep `guard` armed until `addNotificationRequest_withCompletionHandler` takes ownership
    // (or cleans up on denied permission / error via its completion block).
    Some((attachment, guard))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn send_fenced(
    state: &PlatformState,
    title: &str,
    body: &str,
    thumb: Option<TransientThumbnail>,
    item_seq: u64,
    is_test: bool,
    cancel_seq: &AtomicU64,
    enabled: &AtomicBool,
) {
    let _guard = state
        .delivery_lock
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if item_seq < cancel_seq.load(Ordering::Acquire)
        || (!is_test && !enabled.load(Ordering::Acquire))
    {
        return;
    }
    request_authorization_once();
    with_notification_center(|center| {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        if !body.is_empty() {
            content.setBody(&NSString::from_str(body));
        }
        content.setSound(None);
        let mut temp_guard: Option<TempFileGuard> = None;
        if let Some((att, guard)) = thumb.as_ref().and_then(build_temp_png_attachment) {
            let arr = NSArray::from_retained_slice(&[att]);
            content.setAttachments(&arr);
            temp_guard = Some(guard);
        }
        let id = NSString::from_str(NOTIF_ID);
        let request =
            UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
        if let Some(cleanup_path) = temp_guard.as_mut().and_then(TempFileGuard::take_path) {
            // If `usernoted` moved the attachment into its managed store, `remove_file` returns
            // harmless `ENOENT`; if notification permission was denied or delivery failed, this
            // guarantees zero orphaned PNG files ever accumulate in `$TMPDIR`.
            let completion = RcBlock::new(move |_err: *mut NSError| {
                let _ = fs::remove_file(&cleanup_path);
            });
            let completion_ref: &block2::DynBlock<dyn Fn(*mut NSError)> = &completion;
            center.addNotificationRequest_withCompletionHandler(&request, Some(completion_ref));
        } else {
            center.addNotificationRequest_withCompletionHandler(&request, None);
        }
    });
}

pub(super) fn clear(state: &PlatformState) {
    let _guard = state
        .delivery_lock
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    with_notification_center(|center| {
        let id = NSString::from_str(NOTIF_ID);
        let ids = NSArray::from_slice(&[&*id]);
        center.removePendingNotificationRequestsWithIdentifiers(&ids);
        center.removeDeliveredNotificationsWithIdentifiers(&ids);
    });
}

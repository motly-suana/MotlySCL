// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-idle-RAM Linux Freedesktop (`org.freedesktop.Notifications`) notification backend.
//!
//! Uses MotlySCL's existing `zbus 6` crate on the shared Tokio runtime with an ephemeral
//! session bus connection dropped immediately after `Notify` returns, in-memory `image-data`
//! (zero temporary files on disk), `replaces_id` deduplication, `GetCapabilities`-aware body
//! markup escaping, bounded `CloseNotification` on clear, and silent transient hints.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::time::Duration;

use zbus::{Connection, Structure, Variant};

use super::TransientThumbnail;

const DBUS_TIMEOUT: Duration = Duration::from_secs(3);
const CLOSE_TIMEOUT: Duration = Duration::from_millis(1_500);
const EXPIRE_TIMEOUT_MS: i32 = 4_500;

const CAP_UNKNOWN: u8 = 0;
const CAP_PLAIN: u8 = 1;
const CAP_BODY_MARKUP: u8 = 2;

#[derive(Default)]
pub(super) struct PlatformState {
    last_id: AtomicU32,
    body_markup_cap: AtomicU8,
}

/// Escapes Freedesktop notification `body-markup` special characters (`&`, `<`, `>`).
fn escape_body_markup(raw: &str) -> Cow<'_, str> {
    if !raw.bytes().any(|b| matches!(b, b'&' | b'<' | b'>')) {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    Cow::Owned(out)
}

async fn server_supports_body_markup(conn: &Connection, state: &PlatformState) -> bool {
    match state.body_markup_cap.load(Ordering::Acquire) {
        CAP_BODY_MARKUP => return true,
        CAP_PLAIN => return false,
        _ => {}
    }
    let caps_opt = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "GetCapabilities",
            &(),
        )
        .await
        .ok()
        .and_then(|reply| reply.body().deserialize::<Vec<String>>().ok());
    // Cache ONLY when `GetCapabilities` succeeds; leave `CAP_UNKNOWN` on transient D-Bus errors
    // so subsequent sends retry rather than permanently disabling markup escaping.
    let Some(caps) = caps_opt else {
        return false;
    };
    let supported = caps.iter().any(|c| c == "body-markup");
    state.body_markup_cap.store(
        if supported {
            CAP_BODY_MARKUP
        } else {
            CAP_PLAIN
        },
        Ordering::Release,
    );
    supported
}

async fn close_notification_on_conn(conn: &Connection, id: u32) {
    if id == 0 {
        return;
    }
    let _ = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "CloseNotification",
            &(id,),
        )
        .await;
}

pub(super) async fn send(
    state: &PlatformState,
    title: &str,
    body: &str,
    thumb: Option<TransientThumbnail>,
    item_seq: u64,
    cancel_seq: &AtomicU64,
) {
    let replaces_id = state.last_id.load(Ordering::Acquire);
    let fut = async move {
        let conn = Connection::session().await?;
        if item_seq < cancel_seq.load(Ordering::Acquire) {
            return Ok::<u32, zbus::Error>(0);
        }
        let body_wire: Cow<'_, str> = if server_supports_body_markup(&conn, state).await {
            escape_body_markup(body)
        } else {
            Cow::Borrowed(body)
        };
        let mut hints: HashMap<&str, Variant<'_>> = HashMap::with_capacity(5);
        hints.insert("desktop-entry", Variant::from("motly-scl"));
        hints.insert("transient", Variant::from(true));
        hints.insert("suppress-sound", Variant::from(true));
        hints.insert("urgency", Variant::from(1u8));
        if let Some(img) = thumb {
            let w = img.width as i32;
            let h = img.height as i32;
            let rowstride = w.saturating_mul(4);
            // Freedesktop Notifications spec v1.2 `image-data` signature: `(iiibiiay)`
            if let Ok(image_struct) = Structure::builder()
                .add_field(w)
                .add_field(h)
                .add_field(rowstride)
                .add_field(true)
                .add_field(8i32)
                .add_field(4i32)
                .add_field(img.rgba)
                .build()
            {
                hints.insert("image-data", Variant::Structure(image_struct));
            }
        }
        let actions: [&str; 0] = [];
        let reply = conn
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "MotlySCL",
                    replaces_id,
                    "motly-scl",
                    title,
                    body_wire.as_ref(),
                    &actions[..],
                    hints,
                    EXPIRE_TIMEOUT_MS,
                ),
            )
            .await?;
        let new_id: u32 = reply.body().deserialize()?;
        // If disabled/cleared mid-flight, dismiss the newly delivered banner immediately
        // instead of storing a stale ID or leaving an orphaned banner on screen.
        if item_seq < cancel_seq.load(Ordering::Acquire) {
            close_notification_on_conn(&conn, new_id).await;
            drop(conn);
            return Ok::<u32, zbus::Error>(0);
        }
        drop(conn);
        Ok::<u32, zbus::Error>(new_id)
    };

    if let Some(new_id) = tokio::time::timeout(DBUS_TIMEOUT, fut)
        .await
        .ok()
        .and_then(Result::ok)
        .filter(|&id| id != 0 && item_seq >= cancel_seq.load(Ordering::Acquire))
    {
        state.last_id.store(new_id, Ordering::Release);
    }
}

pub(super) fn clear(state: &PlatformState, rt: &tokio::runtime::Handle) {
    let prev_id = state.last_id.swap(0, Ordering::AcqRel);
    state.body_markup_cap.store(CAP_UNKNOWN, Ordering::Release);
    if prev_id != 0 {
        rt.spawn(async move {
            let _ = tokio::time::timeout(CLOSE_TIMEOUT, async move {
                if let Ok(conn) = Connection::session().await {
                    close_notification_on_conn(&conn, prev_id).await;
                }
            })
            .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::escape_body_markup;

    #[test]
    fn escape_body_markup_preserves_plain_text_and_escapes_markup_chars() {
        assert_eq!(escape_body_markup("Daft Punk"), "Daft Punk");
        assert_eq!(
            escape_body_markup("Simon & <b>Garfunkel</b>"),
            "Simon &amp; &lt;b&gt;Garfunkel&lt;/b&gt;"
        );
    }
}

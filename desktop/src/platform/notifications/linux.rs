// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-idle-RAM Linux Freedesktop (`org.freedesktop.Notifications`) notification backend.
//!
//! Uses MotlySCL's existing `zbus 6` crate on the shared Tokio runtime with an ephemeral
//! session bus connection dropped immediately after `Notify` returns, in-memory `image-data`
//! (zero temporary files on disk), `replaces_id` deduplication, and silent transient hints.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use zbus::{Connection, Structure, Variant};

use super::TransientThumbnail;

const DBUS_TIMEOUT: Duration = Duration::from_secs(3);
const EXPIRE_TIMEOUT_MS: i32 = 4_500;

#[derive(Default)]
pub(super) struct PlatformState {
    last_id: AtomicU32,
}

pub(super) async fn send(
    state: &PlatformState,
    title: &str,
    body: &str,
    thumb: Option<TransientThumbnail>,
) {
    let replaces_id = state.last_id.load(Ordering::Acquire);
    let fut = async move {
        let conn = Connection::session().await?;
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
                    body,
                    &actions[..],
                    hints,
                    EXPIRE_TIMEOUT_MS,
                ),
            )
            .await?;
        let new_id: u32 = reply.body().deserialize()?;
        drop(conn);
        Ok::<u32, zbus::Error>(new_id)
    };

    if let Some(new_id) = tokio::time::timeout(DBUS_TIMEOUT, fut)
        .await
        .ok()
        .and_then(Result::ok)
        .filter(|&id| id != 0)
    {
        state.last_id.store(new_id, Ordering::Release);
    }
}

pub(super) fn clear(state: &PlatformState) {
    state.last_id.store(0, Ordering::Release);
}

// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Thin compatibility facade re-exporting the modular `ui::settings` subsystem so all
//! existing callers (`main_view`, `login_view`, `performance_view`, `audio_fx_view`,
//! `overlays`) keep stable imports without churn.

pub use crate::ui::settings::*;

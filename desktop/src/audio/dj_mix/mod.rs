// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Spotify-style DJ Mix, Smart AutoMix & Sample-Accurate Dual-Deck DSP subsystem.
//!
//! Architecture:
//! - [`model`]: `CamelotKey`, `MixPreset`, `AutomationCurve`, `TransitionSpec`, `TrackMixMeta`,
//!   and `TransitionAutomationLut` (precompiled 65-point real-time lookup tables).
//! - [`strip`]: Zero-alloc `PerDeckDjStrip` (3-band LR4 isolator / Bass Swap, resonant
//!   HPF/LPF sweep, off-RT pre-allocated `EchoOutBuffer`) + `DownmixToStereoIfMulti`.
//! - [`deck_bus`]: Sample-accurate `DjDeckBusSource` & `DeckBusHandle` feeding a single
//!   post-mix Master Bus (`EqSource -> MasterFxSource`) with zero RT allocations or drops.
//! - [`analyzer`]: Streaming 0-PCM BPM/Beat-Grid, 12-bin Goertzel Chromagram Camelot key,
//!   ITU-R BS.1770 K-weighted loudness, macro waveform envelope, and prefix `.part` analysis.
//! - [`planner`]: Smart AutoMix strategy selector + Greedy/2-Opt harmonic `smart_reorder_tracks`.

pub mod analyzer;
pub mod deck_bus;
pub mod model;
pub mod planner;
pub mod strip;

pub use model::{
    AutomationCurve, CamelotKey, CurvePoint, DeckAutomationSample, EchoBeatDivision, MixPreset,
    TrackMixMeta, TransitionAutomationLut, TransitionSpec,
};

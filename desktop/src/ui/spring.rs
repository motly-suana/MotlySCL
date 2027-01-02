// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Critically/under-damped second-order spring physics for tactile UI motion
//! (sidebar active-tab indicator, layout switcher pill, Play/Pause & transport buttons).
//!
//! Automatically settles cleanly to the exact target with zero velocity and stops
//! requesting repaints so the event loop stays at `0% CPU` when idle.

use std::cell::{Cell, RefCell};

use egui::{Context, Id};

use crate::ui::theme::animations_enabled;

const MAX_DT_SECS: f32 = 0.05;
const SUBSTEP_SECS: f32 = 1.0 / 120.0;

/// Tuning parameters for an ephemeral hover/press scale spring.
#[derive(Clone, Copy, Debug)]
struct HoverSpringSpec {
    hover_scale: f32,
    press_scale: f32,
    reduced_motion_press_scale: f32,
    stiffness: f32,
    damping: f32,
    pos_eps: f32,
    min_scale: f32,
    max_scale: f32,
}

/// Lively tactile spring for compact transport & action buttons.
const BUTTON_SCALE_SPEC: HoverSpringSpec = HoverSpringSpec {
    hover_scale: 1.07,
    press_scale: 0.90,
    reduced_motion_press_scale: 0.94,
    stiffness: 460.0,
    damping: 24.0,
    pos_eps: 0.0015,
    min_scale: 0.84,
    max_scale: 1.14,
};

/// Gentle critically-damped Apple Music–style lift for the large Now Playing hero cover.
const HERO_COVER_SCALE_SPEC: HoverSpringSpec = HoverSpringSpec {
    hover_scale: 1.035,
    press_scale: 0.97,
    reduced_motion_press_scale: 0.98,
    stiffness: 340.0,
    damping: 36.5,
    pos_eps: 0.0008,
    min_scale: 0.94,
    max_scale: 1.06,
};

#[derive(Clone, Copy, Debug)]
struct HoverSpringSlot {
    id: u64,
    state: SpringState,
    last_seen_frame: u64,
}

/// Flat zero-idle-allocation pool for ephemeral hover/press scale springs.
///
/// Retains `0 B` heap memory while resting (`slots.is_empty()` shrinks to capacity `0`) and
/// immediately prunes slots whose widget unmounted mid-hover (tab switch, modal close, Tray).
#[derive(Default)]
struct HoverSpringPool {
    frame: u64,
    slots: Vec<HoverSpringSlot>,
}

impl HoverSpringPool {
    fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    fn contains(&self, id: u64) -> bool {
        self.slots.iter().any(|s| s.id == id)
    }

    fn remove(&mut self, id: u64) {
        if let Some(idx) = self.slots.iter().position(|s| s.id == id) {
            self.slots.swap_remove(idx);
            self.maybe_shrink();
        }
    }

    fn prune(&mut self) {
        let cur_frame = self.frame;
        self.slots.retain(|s| s.last_seen_frame == cur_frame);
        self.maybe_shrink();
    }

    fn clear(&mut self) {
        self.slots.clear();
        self.slots.shrink_to_fit();
    }

    fn maybe_shrink(&mut self) {
        if self.slots.is_empty() {
            if self.slots.capacity() > 0 {
                self.slots.shrink_to_fit();
            }
        } else if self.slots.capacity() > 16 && self.slots.capacity() > self.slots.len() * 4 {
            self.slots.shrink_to_fit();
        }
    }

    fn step_hover(
        &mut self,
        id: u64,
        hovered: bool,
        pressed: bool,
        spec: HoverSpringSpec,
        timing: (f64, f32),
    ) -> (f32, bool) {
        let (now, stable_dt) = timing;
        let target = if pressed {
            spec.press_scale
        } else if hovered {
            spec.hover_scale
        } else {
            1.0
        };
        let existing_idx = self.slots.iter().position(|s| s.id == id);
        if !hovered && !pressed && existing_idx.is_none() {
            return (1.0, false);
        }

        let vel_eps = (spec.pos_eps * 12.0).max(0.01);
        let cur_frame = self.frame;
        if let Some(idx) = existing_idx {
            let slot = &mut self.slots[idx];
            slot.last_seen_frame = cur_frame;
            let raw_dt = (now - slot.state.last_time) as f32;
            slot.state.last_time = now;
            let at_target =
                (slot.state.pos - target).abs() <= spec.pos_eps && slot.state.vel.abs() <= vel_eps;
            let eff_dt = effective_spring_dt(raw_dt, stable_dt, at_target);
            let moving = slot.state.step(
                target,
                eff_dt,
                spec.stiffness,
                spec.damping,
                spec.pos_eps,
                vel_eps,
            );
            let pos = slot.state.pos;
            if !hovered && !pressed && !moving {
                self.slots.swap_remove(idx);
                self.maybe_shrink();
                return (1.0, false);
            }
            (pos.clamp(spec.min_scale, spec.max_scale), moving)
        } else {
            // Seed from rest (`1.0`) so hovering an evicted widget ramps smoothly from Frame 0
            // instead of snapping straight to `target`.
            let mut state = SpringState::new(1.0, now);
            let at_target = (1.0 - target).abs() <= spec.pos_eps;
            let eff_dt = effective_spring_dt(0.0, stable_dt, at_target);
            let moving = state.step(
                target,
                eff_dt,
                spec.stiffness,
                spec.damping,
                spec.pos_eps,
                vel_eps,
            );
            let pos = state.pos.clamp(spec.min_scale, spec.max_scale);
            self.slots.push(HoverSpringSlot {
                id,
                state,
                last_seen_frame: cur_frame,
            });
            (pos, moving)
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.slots.len()
    }

    #[cfg(test)]
    fn capacity(&self) -> usize {
        self.slots.capacity()
    }
}

thread_local! {
    static SPRING_ACTIVE_THIS_FRAME: Cell<bool> = const { Cell::new(false) };
    static HOVER_SPRING_POOL: RefCell<HoverSpringPool> = RefCell::new(HoverSpringPool::default());
}

/// Resets the per-frame active-spring flag and advances the hover-spring frame epoch
/// at the beginning of `MotlyApp::update`.
pub(crate) fn begin_frame() {
    SPRING_ACTIVE_THIS_FRAME.with(|flag| flag.set(false));
    HOVER_SPRING_POOL.with(|pool| pool.borrow_mut().begin_frame());
}

/// Drops any hover-scale spring whose widget did not render during the current frame
/// and frees backing capacity when empty (`0 B` idle RAM, zero unmount leaks).
pub(crate) fn prune() {
    HOVER_SPRING_POOL.with(|pool| pool.borrow_mut().prune());
}

/// Immediately clears all ephemeral hover-scale springs (e.g. tab leave, Tray sleep, Reset).
pub(crate) fn clear_ephemeral() {
    HOVER_SPRING_POOL.with(|pool| pool.borrow_mut().clear());
}

/// Marks a UI spring / transition active on the current frame so `runner.rs` preserves
/// full native VSync cadence without applying the free-hover throttle or idle sleep clamp.
pub(crate) fn mark_active() {
    SPRING_ACTIVE_THIS_FRAME.with(|flag| flag.set(true));
}

/// Returns `true` if any UI spring moved or was triggered during the current frame.
pub(crate) fn any_active_this_frame() -> bool {
    SPRING_ACTIVE_THIS_FRAME.with(Cell::get)
}

/// Reads the current cached spring position without advancing or allocating state.
pub(crate) fn peek_f32(ctx: &Context, id: Id) -> Option<f32> {
    ctx.data(|d| d.get_temp::<SpringState>(id).map(|s| s.pos))
}

/// Immediately discards a cached spring entry so hidden overlays/modals resume at
/// rest (`0.0`) without flashing or burning wake frames after restoring from Tray.
pub(crate) fn clear_key(ctx: &Context, id: Id) {
    ctx.data_mut(|d| {
        d.remove_temp::<SpringState>(id);
    });
}

/// Caps elapsed spring time by `egui::InputState::stable_dt` as well as `MAX_DT_SECS`
/// so the first frame after reactive idle sleep ramps smoothly from rest instead of
/// teleporting `50ms` in a single frame.
pub(crate) fn effective_spring_dt(raw_dt: f32, stable_dt: f32, at_target: bool) -> f32 {
    let clamped_raw = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, MAX_DT_SECS)
    } else {
        0.0
    };
    let safe_stable = if stable_dt.is_finite() && stable_dt > 0.0 {
        stable_dt.clamp(0.0, MAX_DT_SECS)
    } else {
        clamped_raw
    };
    let dt = clamped_raw.min(safe_stable);
    if dt <= 1e-6 && !at_target {
        SUBSTEP_SECS
    } else {
        dt
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SpringState {
    pub pos: f32,
    pub vel: f32,
    pub last_time: f64,
}

impl SpringState {
    pub const fn new(initial: f32, now: f64) -> Self {
        Self {
            pos: initial,
            vel: 0.0,
            last_time: now,
        }
    }

    /// Advances the spring toward `target` over `dt` seconds using sub-stepped
    /// semi-implicit Euler integration so high stiffness never destabilizes on frame drops.
    /// Returns `true` while still in motion (caller should request a repaint).
    pub fn step(
        &mut self,
        target: f32,
        dt: f32,
        stiffness: f32,
        damping: f32,
        pos_eps: f32,
        vel_eps: f32,
    ) -> bool {
        if !target.is_finite() {
            self.vel = 0.0;
            return false;
        }
        if !self.pos.is_finite() || !self.vel.is_finite() {
            self.pos = target;
            self.vel = 0.0;
            return false;
        }

        let total_dt = dt.clamp(0.0, MAX_DT_SECS);
        if total_dt > 0.0 {
            let steps = ((total_dt / SUBSTEP_SECS).ceil() as usize).clamp(1, 8);
            let h = total_dt / (steps as f32);
            for _ in 0..steps {
                let force = -stiffness * (self.pos - target) - damping * self.vel;
                self.vel += force * h;
                self.pos += self.vel * h;
            }
        }

        if (self.pos - target).abs() <= pos_eps && self.vel.abs() <= vel_eps {
            self.pos = target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }
}

/// Evaluates a 1D physical spring stored in `egui`'s per-widget memory.
/// Returns `(position, velocity)`. When `animations_enabled()` is `false`
/// (e.g. Ultra-Lite / Reduce Motion), snaps immediately to `target` with zero repaint overhead.
pub fn spring_f32(
    ctx: &Context,
    id: Id,
    target: f32,
    stiffness: f32,
    damping: f32,
    pos_eps: f32,
) -> (f32, f32) {
    let (now, stable_dt) = ctx.input(|i| (i.time, i.stable_dt));
    if !animations_enabled() {
        ctx.data_mut(|d| {
            d.remove_temp::<SpringState>(id);
        });
        return (target, 0.0);
    }

    let (mut state, is_new) = ctx.data_mut(|d| match d.get_temp::<SpringState>(id) {
        Some(existing) => (existing, false),
        None => (SpringState::new(target, now), true),
    });

    if is_new {
        ctx.data_mut(|d| {
            d.insert_temp(id, state);
        });
        return (target, 0.0);
    }

    let raw_dt = (now - state.last_time) as f32;
    state.last_time = now;

    let vel_eps = (pos_eps * 12.0).max(0.01);
    let at_target = (state.pos - target).abs() <= pos_eps && state.vel.abs() <= vel_eps;
    let eff_dt = effective_spring_dt(raw_dt, stable_dt, at_target);
    let moving = state.step(target, eff_dt, stiffness, damping, pos_eps, vel_eps);

    ctx.data_mut(|d| {
        d.insert_temp(id, state);
    });

    if moving {
        mark_active();
        ctx.request_repaint();
    }

    (state.pos, state.vel)
}

/// Evaluates an ephemeral 1D physical spring (popovers, drawers, modals) that inserts zero
/// state into `ctx.data` while resting at `rest_value` and removes its entry as soon as it
/// settles back at `rest_value` — guaranteeing `0 B` memory retention when closed.
#[allow(clippy::too_many_arguments)]
pub fn spring_ephemeral_f32(
    ctx: &Context,
    id: Id,
    target: f32,
    stiffness: f32,
    damping: f32,
    pos_eps: f32,
    rest_value: f32,
) -> f32 {
    if !animations_enabled() {
        ctx.data_mut(|d| {
            d.remove_temp::<SpringState>(id);
        });
        return target;
    }
    let at_rest_target = (target - rest_value).abs() <= pos_eps;
    if at_rest_target && ctx.data(|d| d.get_temp::<SpringState>(id).is_none()) {
        return rest_value;
    }
    // Seed from `rest_value` when opening from an evicted state so the very first frame animates
    // smoothly from `rest_value -> target` instead of snapping to `target`.
    let needs_seed = !at_rest_target && ctx.data(|d| d.get_temp::<SpringState>(id).is_none());
    if needs_seed {
        let now = ctx.input(|i| i.time);
        ctx.data_mut(|d| {
            d.insert_temp(id, SpringState::new(rest_value, now));
        });
    }
    let (pos, vel) = spring_f32(ctx, id, target, stiffness, damping, pos_eps);
    let vel_eps = (pos_eps * 12.0).max(0.01);
    if at_rest_target && (pos - rest_value).abs() <= pos_eps && vel.abs() <= vel_eps {
        ctx.data_mut(|d| {
            d.remove_temp::<SpringState>(id);
        });
        return rest_value;
    }
    pos
}

/// Critically-damped ephemeral `0.0..=1.0` spring for floating popovers, drawers, and modals
/// (~200 ms open/close glide, `0 B` heap retention once settled closed).
pub fn overlay_open_spring(ctx: &Context, id_key: &'static str, open: bool) -> f32 {
    spring_ephemeral_f32(
        ctx,
        Id::new(id_key),
        if open { 1.0 } else { 0.0 },
        420.0,
        34.0,
        0.003,
        0.0,
    )
    .clamp(0.0, 1.0)
}

fn eval_hover_scale(
    ctx: &Context,
    id: Id,
    hovered: bool,
    pressed: bool,
    spec: HoverSpringSpec,
) -> f32 {
    let key = id.value();
    if !animations_enabled() {
        HOVER_SPRING_POOL.with(|pool| pool.borrow_mut().remove(key));
        return if pressed {
            spec.reduced_motion_press_scale
        } else {
            1.0
        };
    }
    if !hovered && !pressed {
        let has_slot = HOVER_SPRING_POOL.with(|pool| pool.borrow().contains(key));
        if !has_slot {
            return 1.0;
        }
    }
    let timing = ctx.input(|i| (i.time, i.stable_dt));
    let (scale, moving) = HOVER_SPRING_POOL.with(|pool| {
        pool.borrow_mut()
            .step_hover(key, hovered, pressed, spec, timing)
    });
    if moving {
        mark_active();
        ctx.request_repaint();
    }
    scale
}

/// Tactile physical spring scale for Play/Pause and action buttons
/// (gentle swell on hover, crisp press compression, lively spring-back on release).
/// Stored in [`HoverSpringPool`]: seeds from `1.0` on hover entry (zero Frame-0 snap),
/// keeps `0 B` heap when resting, and prunes automatically if the widget unmounts mid-hover.
pub fn spring_button_scale(ctx: &Context, id: Id, hovered: bool, pressed: bool) -> f32 {
    eval_hover_scale(ctx, id, hovered, pressed, BUTTON_SCALE_SPEC)
}

/// Subtle Apple Music–style critically-damped hover/press spring for large Now Playing hero art.
pub fn spring_cover_scale(ctx: &Context, id: Id, hovered: bool, pressed: bool) -> f32 {
    eval_hover_scale(ctx, id, hovered, pressed, HERO_COVER_SCALE_SPEC)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_cleanly_to_exact_target_with_zero_velocity() {
        let mut s = SpringState::new(0.0, 0.0);
        let mut moving = true;
        for _ in 0..180 {
            moving = s.step(120.0, 1.0 / 60.0, 380.0, 28.0, 0.15, 1.5);
            if !moving {
                break;
            }
        }
        assert!(!moving, "spring should settle cleanly within 3 seconds");
        assert_eq!(s.pos, 120.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn underdamped_spring_produces_smooth_overshoot_without_exploding() {
        let mut s = SpringState::new(1.0, 0.0);
        let mut max_pos = 1.0_f32;
        for _ in 0..90 {
            s.step(1.07, 1.0 / 60.0, 460.0, 24.0, 0.001, 0.01);
            max_pos = max_pos.max(s.pos);
            assert!(s.pos.is_finite() && s.vel.is_finite());
        }
        assert!(max_pos > 1.07, "underdamped spring should subtly overshoot");
        assert!(max_pos < 1.13, "overshoot must stay well-bounded");
        assert!((s.pos - 1.07).abs() < 0.002);
    }

    #[test]
    fn large_dt_and_non_finite_values_stay_safe() {
        let mut s = SpringState::new(10.0, 0.0);
        let _ = s.step(200.0, 5.0, 400.0, 26.0, 0.1, 1.0);
        assert!(s.pos.is_finite() && s.vel.is_finite());
        assert!(!s.step(f32::NAN, 0.016, 400.0, 26.0, 0.1, 1.0));
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn critically_damped_spring_reverses_mid_flight_without_overshoot() {
        let mut s = SpringState::new(0.0, 0.0);
        for _ in 0..8 {
            s.step(1.0, 1.0 / 60.0, 280.0, 33.5, 0.002, 0.02);
        }
        assert!(s.pos > 0.25 && s.pos < 0.85 && s.vel > 0.0);
        // Reverse target mid-flight; momentum should decelerate smoothly back to 0.0 without exploding
        let mut moving = true;
        for _ in 0..120 {
            moving = s.step(0.0, 1.0 / 60.0, 280.0, 33.5, 0.002, 0.02);
            assert!(s.pos >= -0.02 && s.pos <= 1.02);
            if !moving {
                break;
            }
        }
        assert!(!moving);
        assert_eq!(s.pos, 0.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn effective_spring_dt_caps_idle_sleep_gap_to_stable_dt_and_seeds_zero_dt() {
        let frame_60hz = 1.0_f32 / 60.0;
        // After a long reactive idle sleep (5s raw gap), clamp to predicted stable_dt (~16.67ms)
        // instead of teleporting MAX_DT_SECS (50ms) on Frame 1.
        let after_idle = effective_spring_dt(5.0, frame_60hz, false);
        assert!((after_idle - frame_60hz).abs() < 1e-6);

        // Zero-dt wake when off target seeds one gentle 120Hz substep so motion starts cleanly.
        assert!((effective_spring_dt(0.0, frame_60hz, false) - SUBSTEP_SECS).abs() < 1e-6);
        // Zero-dt while already settled stays 0.0.
        assert_eq!(effective_spring_dt(0.0, frame_60hz, true), 0.0);
        // Non-finite / zero stable_dt falls back cleanly to clamped raw_dt.
        assert!((effective_spring_dt(0.012, f32::NAN, false) - 0.012).abs() < 1e-6);
        assert!((effective_spring_dt(0.25, 0.0, false) - MAX_DT_SECS).abs() < 1e-6);
    }

    #[test]
    fn sidebar_macos_spring_reaches_90_percent_near_220ms_without_overshoot() {
        let mut s = SpringState::new(1.0, 0.0);
        let dt = 1.0_f32 / 60.0;
        // Frame 1 with stable_dt should ramp gently (< 6% of travel), never teleport +25%.
        let moving_f1 = s.step(0.0, dt, 320.0, 35.8, 0.002, 0.024);
        assert!(moving_f1);
        assert!(
            1.0 - s.pos < 0.06,
            "first frame must ease smoothly from rest, got expand_t={}",
            1.0 - s.pos
        );
        // At ~217ms (13 frames at 60Hz), critically damped macOS spring reaches ~90% completion.
        for _ in 1..13 {
            s.step(0.0, dt, 320.0, 35.8, 0.002, 0.024);
            assert!(
                (0.0..=1.0).contains(&s.pos),
                "critically damped sidebar must not overshoot: {}",
                s.pos
            );
        }
        let expand_217ms = 1.0 - s.pos;
        assert!(
            (0.85..=0.95).contains(&expand_217ms),
            "expected ~90% near 220ms, got {expand_217ms}"
        );
        // Settles cleanly with zero residual velocity within 1 second.
        let mut moving = true;
        for _ in 0..60 {
            moving = s.step(0.0, dt, 320.0, 35.8, 0.002, 0.024);
            assert!((0.0..=1.0).contains(&s.pos));
            if !moving {
                break;
            }
        }
        assert!(!moving);
        assert_eq!(s.pos, 0.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn active_spring_flag_resets_per_frame() {
        begin_frame();
        assert!(!any_active_this_frame());
        mark_active();
        assert!(any_active_this_frame());
        begin_frame();
        assert!(!any_active_this_frame());
    }

    #[test]
    fn hover_pool_ramps_from_rest_instead_of_snapping_and_reclaims_memory() {
        let mut pool = HoverSpringPool::default();
        let dt = 1.0_f32 / 60.0;
        let id = 42_u64;

        // Resting widget inserts zero state and retains 0 B heap capacity.
        pool.begin_frame();
        let (rest_sc, rest_moving) = pool.step_hover(id, false, false, BUTTON_SCALE_SPEC, (0.0, dt));
        assert_eq!(rest_sc, 1.0);
        assert!(!rest_moving);
        assert_eq!(pool.len(), 0);
        assert_eq!(pool.capacity(), 0);

        // Hovering from an evicted/resting state MUST seed from 1.0 and ramp smoothly,
        // never snapping straight to 1.07 on Frame 0.
        pool.begin_frame();
        let (f0, m0) = pool.step_hover(id, true, false, BUTTON_SCALE_SPEC, (5.0, dt));
        assert!(m0, "hover entry must start animating and request repaints");
        assert!(
            f0 > 1.0 && f0 < 1.015,
            "Frame 0 must ease gently from 1.0 instead of snapping to 1.07, got {f0}"
        );
        assert_eq!(pool.len(), 1);

        // Converge to settled hover target (1.07) and stop requesting repaints (0% CPU).
        let mut t = 5.0_f64;
        let mut sc = f0;
        let mut moving = m0;
        for _ in 0..90 {
            t += f64::from(dt);
            pool.begin_frame();
            (sc, moving) = pool.step_hover(id, true, false, BUTTON_SCALE_SPEC, (t, dt));
            if !moving {
                break;
            }
        }
        assert!(!moving, "hover spring must settle cleanly");
        assert!((sc - BUTTON_SCALE_SPEC.hover_scale).abs() < 0.002);

        // Leave after a long idle pause (10s): stable_dt caps first frame, then settles and frees heap.
        t += 10.0;
        pool.begin_frame();
        let (exit0, exit_m0) = pool.step_hover(id, false, false, BUTTON_SCALE_SPEC, (t, dt));
        assert!(exit_m0);
        assert!(
            exit0 > 1.04 && exit0 < BUTTON_SCALE_SPEC.hover_scale,
            "hover exit after idle pause must ramp smoothly, got {exit0}"
        );
        for _ in 0..90 {
            t += f64::from(dt);
            pool.begin_frame();
            (sc, moving) = pool.step_hover(id, false, false, BUTTON_SCALE_SPEC, (t, dt));
            if !moving {
                break;
            }
        }
        assert!(!moving);
        assert_eq!(sc, 1.0);
        assert_eq!(pool.len(), 0);
        assert_eq!(pool.capacity(), 0);
    }

    #[test]
    fn hero_cover_spring_converges_gently_to_1035_without_overshoot() {
        let mut pool = HoverSpringPool::default();
        let dt = 1.0_f32 / 60.0;
        let id = 99_u64;

        pool.begin_frame();
        let (f0, m0) = pool.step_hover(id, true, false, HERO_COVER_SCALE_SPEC, (1.0, dt));
        assert!(m0);
        assert!(
            f0 > 1.0 && f0 < 1.006,
            "hero cover Frame 0 must lift subtly from 1.0, got {f0}"
        );

        let mut t = 1.0_f64;
        let mut sc = f0;
        let mut moving = m0;
        for _ in 0..90 {
            t += f64::from(dt);
            pool.begin_frame();
            (sc, moving) = pool.step_hover(id, true, false, HERO_COVER_SCALE_SPEC, (t, dt));
            assert!(
                (1.0..=HERO_COVER_SCALE_SPEC.hover_scale + 0.001).contains(&sc),
                "critically-damped hero cover must not bounce above target: {sc}"
            );
            if !moving {
                break;
            }
        }
        assert!(!moving, "hero cover spring must settle cleanly");
        assert!((sc - HERO_COVER_SCALE_SPEC.hover_scale).abs() <= HERO_COVER_SCALE_SPEC.pos_eps);
    }

    #[test]
    fn hover_pool_prunes_unmounted_widgets_and_clear_ephemeral_frees_heap() {
        let mut pool = HoverSpringPool::default();
        let dt = 1.0_f32 / 60.0;

        // Frame 1: widget hovered (active in pool).
        pool.begin_frame();
        let (_, moving) = pool.step_hover(7, true, false, BUTTON_SCALE_SPEC, (1.0, dt));
        assert!(moving);
        pool.prune();
        assert_eq!(pool.len(), 1);

        // Frame 2: widget unmounts mid-hover (never calls step_hover); prune frees immediately.
        pool.begin_frame();
        pool.prune();
        assert_eq!(pool.len(), 0);
        assert_eq!(pool.capacity(), 0);

        // Explicit clear also drops slots and frees capacity immediately.
        pool.begin_frame();
        let _ = pool.step_hover(8, true, true, HERO_COVER_SCALE_SPEC, (2.0, dt));
        assert_eq!(pool.len(), 1);
        pool.clear();
        assert_eq!(pool.len(), 0);
        assert_eq!(pool.capacity(), 0);
    }

    #[test]
    fn public_spring_cover_scale_marks_active_on_hover_entry_from_rest() {
        clear_ephemeral();
        let ctx = Context::default();
        let id = Id::new("test_hero_cover_entry");

        // Frame 1 at rest: no motion, not active.
        let mut f0_scale = 0.0_f32;
        let _ = ctx.run(
            egui::RawInput {
                time: Some(1.0),
                ..Default::default()
            },
            |ctx| {
                begin_frame();
                let rest = spring_cover_scale(ctx, id, false, false);
                assert_eq!(rest, 1.0);
                assert!(!any_active_this_frame());
                prune();
            },
        );

        // Frame 2 pointer enters: ramps from 1.0 (never snaps to 1.035) and marks active.
        let _ = ctx.run(
            egui::RawInput {
                time: Some(2.5),
                ..Default::default()
            },
            |ctx| {
                begin_frame();
                f0_scale = spring_cover_scale(ctx, id, true, false);
                assert!(any_active_this_frame());
                prune();
            },
        );
        assert!(
            f0_scale > 1.0 && f0_scale < 1.006,
            "expected smooth Frame-0 ramp from 1.0, got {f0_scale}"
        );
        clear_ephemeral();
    }
}

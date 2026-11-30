//! Motion durations, easing curves and reduced-motion helpers.
//!
//! Motion is restrained and short (<= 240ms). High-frequency keyboard actions
//! (switcher open/close, shortcuts, theme switches) always use [`INSTANT`].
//! Never use `ease-in` for UI transitions; entrances and interactive feedback
//! decelerate via [`ease_out`].
//!
//! Where motion is used, and with which token:
//!
//! - A card arriving by the composer (permission, question) and a notice
//!   arriving above it fade in and rise [`APPEAR_RISE`] over [`APPEAR`].
//! - Content under an opened disclosure fades in over [`DISCLOSURE`].
//! - A row's state mark that settles from running to done fades in over
//!   [`SETTLE`].
//! - The choices of a newly presented request rise from
//!   [`SETTLING_OPACITY`] to full strength over the request's settling time,
//!   so they read as "not yet" and arrive ready.
//! - Hover and press fills change at once: they are seen tens of times a
//!   minute.
//! - The switcher, menus and dialogs open at once: they answer the keyboard.
//!
//! Streamed text never animates. Every animation is a one-shot GPUI
//! animation, so an idle window stops drawing when it ends, and GPUI renders
//! the end state at once when [`App::reduce_motion`] is set. [`follow_system`]
//! sets it from the system's Reduce motion setting.

#[cfg(target_os = "macos")]
mod macos;
use std::time::Duration;

use gpui_kit::{App, Pixels, px};

/// Zero duration for keyboard shortcuts, command switcher and theme flips.
pub(crate) const INSTANT: Duration = Duration::ZERO;
/// Crisp micro-feedback for button press, hover tint and focus cues (120ms).
pub(crate) const FAST: Duration = Duration::from_millis(120);
/// Standard UI transitions: popovers, dropdowns, disclosure reveals, exits (180ms).
pub(crate) const NORMAL: Duration = Duration::from_millis(180);
/// Infrequent panel or modal transitions where spatial continuity helps (240ms).
pub(crate) const DELIBERATE: Duration = Duration::from_millis(240);

/// A card or notice arriving in the column (180ms).
pub(crate) const APPEAR: Duration = NORMAL;
/// How far an arriving card or notice rises into place (6px): enough to say
/// "new", too little to move the reader's eye.
pub(crate) const APPEAR_RISE: Pixels = px(6.);
/// Content under a disclosure that opens (120ms).
pub(crate) const DISCLOSURE: Duration = FAST;
/// A row's state mark settling from running to done (180ms).
pub(crate) const SETTLE: Duration = NORMAL;
/// Strength of a new request's choices when they first appear; they reach
/// full strength when the request's settling time ends (0.4).
pub(crate) const SETTLING_OPACITY: f32 = 0.4;
/// Strength of a new request's choices while the settling time runs and the
/// system asks for reduced motion: still, and visibly not yet ready (0.6).
pub(crate) const SETTLING_STILL_OPACITY: f32 = 0.6;

/// Resolve a motion duration, collapsing to [`INSTANT`] when reduced motion is active.
#[must_use]
pub(crate) const fn effective_duration(duration: Duration, reduce_motion: bool) -> Duration {
    if reduce_motion {
        Duration::ZERO
    } else {
        duration
    }
}

/// Resolve a motion duration against GPUI's platform reduced-motion setting.
#[must_use]
pub(crate) fn duration_for(duration: Duration, cx: &App) -> Duration {
    effective_duration(duration, cx.reduce_motion())
}

/// Read the system setting and subscribe to changes for the desktop app.
pub(crate) fn follow_system(_cx: &mut App) {
    #[cfg(target_os = "macos")]
    macos::follow_system(_cx);
}

#[cfg(all(target_os = "macos", feature = "snapshots"))]
pub(crate) fn verify_system(cx: &mut gpui_kit::HeadlessAppContext) -> bool {
    macos::verify(cx)
}

/// Strong ease-out (`cubic-bezier(0.23, 1.0, 0.32, 1.0)`) for entrances and
/// interactive UI feedback: starts immediately and settles without bounce.
#[must_use]
pub(crate) fn ease_out(t: f32) -> f32 {
    cubic_bezier(0.23, 1.0, 0.32, 1.0, t)
}

/// Symmetric ease-in-out (`cubic-bezier(0.77, 0.0, 0.175, 1.0)`) for on-screen
/// movement such as sliding layout chrome out of the way in full screen.
#[must_use]
pub(crate) fn ease_in_out(t: f32) -> f32 {
    cubic_bezier(0.77, 0.0, 0.175, 1.0, t)
}

/// Contextual icon cross-fade curve (`cubic-bezier(0.2, 0.0, 0.0, 1.0)`).
#[must_use]
pub(crate) fn ease_contextual(t: f32) -> f32 {
    cubic_bezier(0.2, 0.0, 0.0, 1.0, t)
}

/// Evaluate a standard CSS `cubic-bezier(x1, y1, x2, y2)` at normalized time `t`.
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let u = solve_bezier_x(x1, x2, t);
    sample_bezier(y1, y2, u)
}

fn sample_bezier(p1: f32, p2: f32, u: f32) -> f32 {
    let inv = 1.0 - u;
    3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
}

fn sample_bezier_derivative(p1: f32, p2: f32, u: f32) -> f32 {
    let inv = 1.0 - u;
    3.0 * inv * inv * p1 + 6.0 * inv * u * (p2 - p1) + 3.0 * u * u * (1.0 - p2)
}

fn solve_bezier_x(x1: f32, x2: f32, target_x: f32) -> f32 {
    let mut u = target_x;
    for _ in 0..6 {
        let error = sample_bezier(x1, x2, u) - target_x;
        if error.abs() < 1e-5 {
            return u;
        }
        let slope = sample_bezier_derivative(x1, x2, u);
        if slope.abs() < 1e-6 {
            break;
        }
        u = (u - error / slope).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..12 {
        let mid = 0.5 * (lo + hi);
        if sample_bezier(x1, x2, mid) < target_x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_motion_collapses_all_durations_to_zero() {
        assert_eq!(effective_duration(FAST, false), FAST);
        assert_eq!(effective_duration(NORMAL, false), NORMAL);
        assert_eq!(effective_duration(FAST, true), Duration::ZERO);
        assert_eq!(effective_duration(DELIBERATE, true), Duration::ZERO);
    }

    #[test]
    fn appearing_and_settling_stay_quiet() {
        assert!(APPEAR <= DELIBERATE && DISCLOSURE <= APPEAR && SETTLE <= APPEAR);
        assert!(APPEAR_RISE <= px(8.));
        const { assert!(SETTLING_OPACITY < SETTLING_STILL_OPACITY && SETTLING_STILL_OPACITY < 1.0) };
    }

    #[test]
    fn durations_stay_within_responsive_ui_budget() {
        assert!(INSTANT < FAST);
        assert!(FAST < NORMAL);
        assert!(NORMAL < DELIBERATE);
        assert!(DELIBERATE <= Duration::from_millis(300));
    }

    #[test]
    fn easing_curves_start_at_zero_end_at_one_and_advance_monotonically() {
        for curve in [ease_out, ease_in_out, ease_contextual] {
            assert_eq!(curve(0.0), 0.0);
            assert_eq!(curve(1.0), 1.0);
            let mut previous = 0.0_f32;
            for step in 1..=20 {
                let value = curve(step as f32 / 20.0);
                assert!(value >= previous - 1e-5);
                assert!(value <= 1.0 + 1e-5);
                previous = value;
            }
        }
        // Ease-out moves quickly early (past 0.7 by halfway).
        assert!(ease_out(0.5) > 0.7);
    }
}

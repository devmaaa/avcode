//! A value that moves toward a target over a duration, and can be sent
//! somewhere else halfway without a jump: the design's CSS transitions as
//! data. Time comes in as an argument, so every step is a pure function.

use std::time::{Duration, Instant};

use super::ease_out;

/// One animated value between 0 and 1: where it started, where it goes,
/// when it set off and how long the whole way takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    length: Duration,
}

impl Tween {
    /// A value resting at `value`.
    #[must_use]
    pub(crate) fn rest(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            start: now,
            length: Duration::ZERO,
        }
    }

    /// Where the value is at `now`, eased out.
    #[must_use]
    pub(crate) fn value(&self, now: Instant) -> f32 {
        let t = self.progress(now);
        self.from + (self.to - self.from) * ease_out(t)
    }

    /// The value it is heading for.
    #[must_use]
    pub(crate) const fn target(&self) -> f32 {
        self.to
    }

    /// Whether the value still moves at `now`.
    #[must_use]
    pub(crate) fn moving(&self, now: Instant) -> bool {
        self.progress(now) < 1.0
    }

    /// Send the value toward `to` from wherever it is at `now`. A full
    /// move (0 to 1) takes `full`; a shorter one takes its share, so a
    /// hover that ends halfway through its fade comes back in half the
    /// time, as a CSS transition that reverses does. The same target keeps
    /// the move that is under way. A zero `full` (reduced motion) arrives
    /// at once.
    #[must_use]
    pub(crate) fn toward(self, to: f32, now: Instant, full: Duration) -> Self {
        if (to - self.to).abs() < f32::EPSILON {
            return self;
        }
        let here = self.value(now);
        let distance = (to - here).abs().min(1.0);
        Self {
            from: here,
            to,
            start: now,
            length: full.mul_f32(distance),
        }
    }

    /// How far along its duration the move is, from 0 to 1.
    fn progress(&self, now: Instant) -> f32 {
        if self.length.is_zero() {
            return 1.0;
        }
        let elapsed = now.saturating_duration_since(self.start);
        (elapsed.as_secs_f32() / self.length.as_secs_f32()).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Duration = Duration::from_millis(100);

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_move_starts_where_it_was_and_ends_on_its_target() {
        let start = Instant::now();
        let tween = Tween::rest(0.0, start).toward(1.0, start, FULL);
        let cases = [
            (0, 0.0, 0.0),
            (50, 0.7, 0.99),
            (100, 1.0, 1.0),
            (400, 1.0, 1.0),
        ];
        for (ms, low, high) in cases {
            let value = tween.value(at(start, ms));
            assert!(
                (low..=high).contains(&value),
                "{ms} ms: {value} outside {low}..={high}"
            );
        }
        assert!(tween.moving(at(start, 50)));
        assert!(!tween.moving(at(start, 100)));
    }

    #[test]
    fn an_interrupted_move_turns_back_without_a_jump_and_in_its_share_of_time() {
        let start = Instant::now();
        let going = Tween::rest(0.0, start).toward(1.0, start, FULL);
        let turn = at(start, 20);
        let here = going.value(turn);
        let back = going.toward(0.0, turn, FULL);
        assert!((back.value(turn) - here).abs() < 1e-6, "no jump");
        // The way back is as long as the way it came.
        assert!(back.moving(turn + FULL.mul_f32(here) - Duration::from_millis(1)));
        assert!(!back.moving(turn + FULL.mul_f32(here)));
        assert!(back.value(at(start, 200)).abs() < 1e-6);
    }

    #[test]
    fn the_same_target_keeps_the_move_under_way() {
        let start = Instant::now();
        let going = Tween::rest(0.0, start).toward(1.0, start, FULL);
        assert_eq!(going.toward(1.0, at(start, 40), FULL), going);
        assert!((going.target() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn reduced_motion_arrives_at_once() {
        let start = Instant::now();
        let tween = Tween::rest(0.0, start).toward(1.0, start, Duration::ZERO);
        assert!((tween.value(start) - 1.0).abs() < f32::EPSILON);
        assert!(!tween.moving(start));
    }

    #[test]
    fn a_value_at_rest_stays_put() {
        let start = Instant::now();
        let tween = Tween::rest(0.4, start);
        assert!((tween.value(at(start, 30)) - 0.4).abs() < f32::EPSILON);
        assert!(!tween.moving(start));
    }
}

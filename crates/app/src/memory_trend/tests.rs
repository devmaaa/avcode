//! The judge on generated series: 140 simulated minutes, 20 of warm-up, as
//! the short soak runs, with memory rounded to 16 KiB and a
//! little deterministic noise where said.

use super::*;

const MINUTES: usize = 140;
const WARMUP: usize = 20;
const KIB: f64 = 1024.;
const MIB: f64 = 1024. * 1024.;
const CEILING: f64 = 32. * MIB;

/// A series: the charge at each minute, and the memory's own growth.
fn series(charge: impl Fn(usize) -> f64, footprint: impl Fn(usize) -> f64) -> Vec<Sample> {
    (0..MINUTES)
        .map(|minute| {
            let charge = charge(minute);
            let bytes = 128. * MIB + charge + footprint(minute);
            Sample {
                memory: (bytes / (16. * KIB)).floor() * 16. * KIB,
                charge,
            }
        })
        .collect()
}

fn flat_charge(_: usize) -> f64 {
    6. * MIB
}

/// Noise of up to four pages either way, the same every run.
fn noise(minute: usize) -> f64 {
    let hashed = (minute as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 61;
    (hashed as f64 - 4.) * 16. * KIB
}

fn verdict(samples: &[Sample]) -> Option<Failure> {
    judge(samples, WARMUP, CEILING).1
}

#[test]
fn a_flat_run_passes_with_and_without_noise() {
    assert_eq!(verdict(&series(flat_charge, |_| 0.)), None);
    assert_eq!(verdict(&series(flat_charge, noise)), None);
}

#[test]
fn a_sustained_leak_fails_above_the_allowance_and_passes_at_it() {
    let exact = |rate: f64| {
        (0..MINUTES)
            .map(|minute| Sample {
                memory: 128. * MIB + rate * KIB * minute as f64,
                charge: 6. * MIB,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(verdict(&exact(64.)), None);
    assert_eq!(
        verdict(&series(flat_charge, |minute| 60. * KIB * minute as f64)),
        None
    );
    for rate in [80., 100.] {
        let leaking = series(flat_charge, |minute| rate * KIB * minute as f64);
        assert_eq!(verdict(&leaking), Some(Failure::Growing), "{rate} KiB/min");
        let noisy = series(flat_charge, |minute| {
            rate * KIB * minute as f64 + noise(minute)
        });
        assert_eq!(
            verdict(&noisy),
            Some(Failure::Growing),
            "{rate} KiB/min, noisy"
        );
    }
}

#[test]
fn a_single_step_anywhere_does_not_fail_a_clean_run() {
    for at in WARMUP..MINUTES {
        let step = move |minute: usize| if minute >= at { 8. * MIB } else { 0. };
        assert_eq!(verdict(&series(flat_charge, step)), None, "step at {at}");
        // The same step spread over six minutes, as the allocator did once.
        let ramp = move |minute: usize| 8. * MIB * (minute.saturating_sub(at).min(6) as f64) / 6.;
        assert_eq!(verdict(&series(flat_charge, ramp)), None, "ramp at {at}");
    }
}

#[test]
fn a_step_with_a_small_leak_passes_and_with_a_large_one_fails() {
    let step = |minute: usize| if minute >= 80 { 8. * MIB } else { 0. };
    let small = series(flat_charge, |minute| {
        step(minute) + 16. * KIB * minute as f64
    });
    assert_eq!(verdict(&small), None);
    let large = series(flat_charge, |minute| {
        step(minute) + 100. * KIB * minute as f64
    });
    assert_eq!(verdict(&large), Some(Failure::Growing));
}

#[test]
fn a_charge_still_growing_is_never_subtracted_from_a_leak() {
    let growing = |minute: usize| 2. * MIB + 48. * KIB * minute as f64;
    for leak in [0., 80., 100.] {
        let samples = series(growing, |minute| leak * KIB * minute as f64);
        assert_eq!(
            verdict(&samples),
            Some(Failure::NoPlateau),
            "{leak} KiB/min"
        );
    }
}

#[test]
fn growth_before_the_plateau_is_not_judged_and_cannot_hide_a_later_leak() {
    let filling = |minute: usize| 2. * MIB + 100. * KIB * minute.min(40) as f64;
    let (clean, failure) = judge(&series(filling, |_| 0.), WARMUP, CEILING);
    assert_eq!(failure, None);
    assert!((37..=40).contains(&clean.plateau), "{}", clean.plateau);
    let leaking = series(filling, |minute| 80. * KIB * minute as f64);
    assert_eq!(verdict(&leaking), Some(Failure::Growing));
}

#[test]
fn a_charge_over_its_ceiling_fails() {
    let over = series(|_| 33. * MIB, |_| 0.);
    assert_eq!(verdict(&over), Some(Failure::OverCeiling));
}

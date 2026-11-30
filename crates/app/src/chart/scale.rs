//! Linear axis domains with human-readable tick positions.

/// Computed linear axis domain and human-readable tick positions.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NiceScale {
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) ticks: Vec<f64>,
}

impl NiceScale {
    /// Compute clean axis bounds and evenly spaced ticks covering `[raw_min, raw_max]`.
    pub(crate) fn compute(
        raw_min: f64,
        raw_max: f64,
        include_zero: bool,
        target_ticks: usize,
    ) -> Self {
        let count = target_ticks.clamp(2, 8);
        let (mut lo, mut hi) = (raw_min.min(raw_max), raw_min.max(raw_max));
        if include_zero {
            lo = lo.min(0.0);
            hi = hi.max(0.0);
        }
        if (hi - lo).abs() < 1e-12 {
            return flat_scale(lo, include_zero);
        }
        let step = nice_step((hi - lo) / (count - 1) as f64);
        let min = (lo / step).floor() * step;
        let max = (hi / step).ceil() * step;
        let ticks = build_ticks(min, max, step);
        Self { min, max, ticks }
    }

    /// Map a value onto `[0.0, 1.0]` along this scale.
    pub(crate) fn ratio(&self, value: f64) -> f32 {
        let span = self.max - self.min;
        if span.abs() < 1e-12 {
            return 0.0;
        }
        ((value - self.min) / span) as f32
    }
}

fn flat_scale(value: f64, include_zero: bool) -> NiceScale {
    if value.abs() < 1e-12 {
        return NiceScale {
            min: 0.0,
            max: 1.0,
            ticks: vec![0.0, 0.5, 1.0],
        };
    }
    if include_zero {
        let step = nice_step(value.abs() / 2.0);
        let bound = (value.abs() / step).ceil() * step;
        return if value > 0.0 {
            NiceScale {
                min: 0.0,
                max: bound,
                ticks: vec![0.0, bound / 2.0, bound],
            }
        } else {
            NiceScale {
                min: -bound,
                max: 0.0,
                ticks: vec![-bound, -bound / 2.0, 0.0],
            }
        };
    }
    let pad = nice_step(value.abs() * 0.2).max(1.0);
    NiceScale {
        min: value - pad,
        max: value + pad,
        ticks: vec![value - pad, value, value + pad],
    }
}

fn nice_step(raw_step: f64) -> f64 {
    let raw = raw_step.abs();
    if raw == 0.0 || !raw.is_finite() {
        return 1.0;
    }
    let exp = raw.log10().floor();
    let mag = 10_f64.powf(exp);
    let norm = raw / mag;
    let nice = if norm <= 1.0 {
        1.0
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 2.5 {
        2.5
    } else if norm <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * mag
}

fn build_ticks(min: f64, max: f64, step: f64) -> Vec<f64> {
    let mut ticks = Vec::new();
    let mut current = min;
    let limit = max + step * 0.01;
    while current <= limit && ticks.len() < 12 {
        let cleaned = if current.abs() < step * 1e-6 {
            0.0
        } else {
            current
        };
        ticks.push(cleaned);
        current += step;
    }
    if ticks.len() < 2 {
        ticks = vec![min, max];
    }
    ticks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_scale_handles_zeros_negatives_and_outliers() {
        let zeros = NiceScale::compute(0.0, 0.0, true, 5);
        assert_eq!(zeros.min, 0.0);
        assert_eq!(zeros.max, 1.0);

        let mixed = NiceScale::compute(-12.0, 28.0, true, 5);
        assert!(mixed.min <= -12.0);
        assert!(mixed.max >= 28.0);
        assert!(mixed.ticks.contains(&0.0));

        let outlier = NiceScale::compute(0.0, 48_500.0, true, 5);
        assert_eq!(outlier.min, 0.0);
        assert!(outlier.max >= 48_500.0);
        assert!(outlier.ticks.len() >= 3);
    }
}

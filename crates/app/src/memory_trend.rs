//! The soak's memory judge: does the process keep growing once the history
//! windows are full? Pure, over one sample per simulated minute, so it is
//! tested on generated series as well as used by `measure stress`.
//!
//! - The judged minutes start only where the accounted history charge has
//!   reached a verified plateau: its highest value so far grows by at most
//!   [`PLATEAU_TOLERANCE`] from there to the end. A charge still growing is
//!   never subtracted from a leak; the run fails as unjudgeable instead.
//! - The residual (the allocator's live bytes less the accounted charge) is
//!   cut into
//!   [`PIECES`] equal stretches and fitted in each. The median stretch
//!   decides, so a single allocator step, which lands in at most one or two
//!   stretches, cannot fail a clean run, and a sustained leak, which shows
//!   in every stretch, cannot pass.

/// Bytes per minute the residual may keep growing.
pub(crate) const ALLOWED_GROWTH: f64 = 64. * 1024.;
/// How far the charge's peak may still rise after the plateau starts.
pub(crate) const PLATEAU_TOLERANCE: f64 = 256. * 1024.;
/// Stretches the judged minutes are cut into.
pub(crate) const PIECES: usize = 6;
/// The fewest samples in one stretch.
const PIECE_SAMPLES: usize = 8;

/// One simulated minute: the memory judged and the accounted charge.
///
/// The memory is the allocator's live bytes (`malloc` statistics), not the
/// footprint or resident size: those keep counting memory the allocator was
/// given back and kept, and a leak first fills that slack, so it stays out
/// of sight for as long as the slack lasts (measured: a 96 KiB-per-minute
/// leak showed as about 54 KiB per minute in the footprint over two hours).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub(crate) memory: f64,
    pub(crate) charge: f64,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Verdict {
    /// The first judged sample.
    pub(crate) plateau: usize,
    pub(crate) judged: usize,
    pub(crate) piece_slopes: Vec<f64>,
    /// The deciding growth, bytes per minute.
    pub(crate) growth: f64,
    pub(crate) highest_charge: f64,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    OverCeiling,
    NoPlateau,
    Growing,
}

impl Failure {
    #[cfg(feature = "snapshots")]
    pub(crate) fn words(&self) -> &'static str {
        match self {
            Self::OverCeiling => "the soak retained more than the history cache bound",
            Self::NoPlateau => {
                "the history charge never stayed level long enough to judge; its growth would hide a leak"
            }
            Self::Growing => "memory kept growing after the history charge reached its plateau",
        }
    }
}

/// Judges `samples`, ignoring the first `warmup`, against `ceiling` bytes
/// of charge. The verdict is returned with any failure, for the report.
pub(crate) fn judge(samples: &[Sample], warmup: usize, ceiling: f64) -> (Verdict, Option<Failure>) {
    let peaks: Vec<f64> = samples
        .iter()
        .scan(0_f64, |peak, sample| {
            *peak = peak.max(sample.charge);
            Some(*peak)
        })
        .collect();
    let highest = peaks.last().copied().unwrap_or_default();
    let plateau = (warmup..peaks.len())
        .find(|&index| highest - peaks[index] <= PLATEAU_TOLERANCE)
        .unwrap_or(peaks.len());
    let residual: Vec<f64> = samples[plateau.min(samples.len())..]
        .iter()
        .map(|sample| sample.memory - sample.charge)
        .collect();
    let piece = residual.len() / PIECES;
    let piece_slopes: Vec<f64> = if piece >= PIECE_SAMPLES {
        residual
            .chunks_exact(piece)
            .take(PIECES)
            .map(slope)
            .collect()
    } else {
        Vec::new()
    };
    let growth = median(&mut piece_slopes.clone());
    let verdict = Verdict {
        plateau,
        judged: residual.len(),
        piece_slopes,
        growth,
        highest_charge: highest,
    };
    let failure = if highest > ceiling {
        Some(Failure::OverCeiling)
    } else if verdict.piece_slopes.len() < PIECES {
        Some(Failure::NoPlateau)
    } else if growth > ALLOWED_GROWTH {
        Some(Failure::Growing)
    } else {
        None
    };
    (verdict, failure)
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.
    } else {
        values[middle]
    }
}

/// Least-squares slope of evenly spaced samples, per sample.
pub(crate) fn slope(samples: &[f64]) -> f64 {
    let count = samples.len() as f64;
    if count < 2. {
        return 0.;
    }
    let middle = (count - 1.) / 2.;
    let mean = samples.iter().sum::<f64>() / count;
    let (covariance, variance) =
        samples
            .iter()
            .enumerate()
            .fold((0., 0.), |(covariance, variance), (index, value)| {
                let time = index as f64 - middle;
                (covariance + time * (value - mean), variance + time * time)
            });
    covariance / variance
}

#[cfg(test)]
mod tests;

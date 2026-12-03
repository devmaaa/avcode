//! Recessed Wells of 18 and 200 delegated threads: one picture each, then
//! the wheel down the well's body, a frame per step. The well draws only
//! the rows in its window, so the two must cost about the same.

use gpui_kit::component::ThemeMode;

use super::wheel;
use crate::snapshots::measure::report::Samples;
use crate::snapshots::{Result, well};

pub(super) fn play(mode: ThemeMode, samples: &mut Samples) -> Result<()> {
    for count in [18, 200] {
        let (mut fixture, key) = well::measured(count, mode)?;
        samples.picture(&mut fixture)?;
        let phase = format!("well-{count}");
        for _ in 0..40 {
            samples.frame(&mut fixture, &phase, |fixture| {
                wheel(fixture, ("recessed-well-body", key), -48.)
            })?;
        }
    }
    Ok(())
}

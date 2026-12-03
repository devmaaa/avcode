//! How the composer's bar folds as the dock narrows: at the handoff's one
//! width every label but the model's gives way at once, and Send keeps its
//! arrow. Send is never folded away.

/// Which labels the bar's controls keep at a width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fold {
    /// The reasoning word beside the model ("High").
    pub(crate) reasoning: bool,
    /// The permission mode's word ("Ask"); without it the shield shows alone.
    pub(crate) mode: bool,
    /// The folder's name on the New Thread screen.
    pub(crate) folder: bool,
    /// Send's word; without it the arrow shows alone.
    pub(crate) send: bool,
}

/// At or below this dock width the mode's word, the reasoning word with
/// its divider, the folder's name and Send's word hide.
pub(crate) const NARROW: f32 = 440.;

pub(crate) fn fold(width: f32) -> Fold {
    let roomy = width > NARROW;
    Fold {
        reasoning: roomy,
        mode: roomy,
        folder: roomy,
        send: roomy,
    }
}

/// The width of the harness shelf's reasoning column for a deck card
/// `width` wide: 152, and 114 at most [`NARROW`].
pub(crate) fn reasoning_column(width: f32) -> f32 {
    if width > NARROW { 152. } else { 114. }
}

#[cfg(test)]
mod tests {
    use super::{Fold, fold, reasoning_column};

    #[test]
    fn the_reasoning_column_narrows_with_the_deck() {
        assert_eq!(reasoning_column(680.), 152.);
        assert_eq!(reasoning_column(441.), 152.);
        assert_eq!(reasoning_column(440.), 114.);
        assert_eq!(reasoning_column(300.), 114.);
    }

    #[test]
    fn every_label_but_the_model_folds_at_one_width() {
        let all = Fold {
            reasoning: true,
            mode: true,
            folder: true,
            send: true,
        };
        let none = Fold {
            reasoning: false,
            mode: false,
            folder: false,
            send: false,
        };
        let cases = [(804., all), (441., all), (440., none), (200., none)];
        for (width, expected) in cases {
            assert_eq!(fold(width), expected, "{width}");
        }
    }
}

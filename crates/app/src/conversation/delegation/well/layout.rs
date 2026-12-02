//! Where a Recessed Well's rows go: the grid for the well's width, each
//! row's height, the body's height (never more than 288) and which rows
//! are in view. Heights come from a row's kind, never from measuring text,
//! so a well of 200 rows draws only the dozen in its window.

use std::ops::Range;

use gpui_kit::{Pixels, px};

/// A well this wide or narrower puts a row's file on a second line and
/// leaves out the time.
pub(crate) const NARROW: Pixels = px(480.);
/// The body's padding around its rows, and the gap between rows.
pub(crate) const PAD: Pixels = px(5.);
pub(crate) const GAP: Pixels = px(2.);
/// The tallest the body grows before it scrolls inside the well.
pub(crate) const BODY_MAX: Pixels = px(288.);
/// A one-line row, a row with its file on a second line, and the line
/// under a row that asks to confirm a cancellation.
pub(crate) const ROW: Pixels = px(36.);
pub(crate) const TWO_LINES: Pixels = px(48.);
pub(crate) const CONFIRM: Pixels = px(34.);
/// Rows drawn past each end of the window, so a quick wheel never shows
/// a gap before the next frame.
const OVERSCAN: usize = 2;

/// How a row lays out its parts at the well's width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grid {
    /// Mark | title | file | state, time and chevron on one line.
    Wide,
    /// Mark | title | state and chevron; the file under the title.
    Narrow,
}

impl Grid {
    pub(crate) fn of(width: Pixels) -> Self {
        if width <= NARROW {
            Self::Narrow
        } else {
            Self::Wide
        }
    }

    pub(crate) fn shows_time(self) -> bool {
        self == Self::Wide
    }

    /// A row's height: two lines only for a file under a narrow title,
    /// plus the confirmation line while one is asked.
    pub(crate) fn pitch(self, has_file: bool, confirming: bool) -> Pixels {
        let line = if self == Self::Narrow && has_file {
            TWO_LINES
        } else {
            ROW
        };
        if confirming { line + CONFIRM } else { line }
    }
}

/// The rows in view and the space standing in for the rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Slice {
    pub(crate) rows: Range<usize>,
    pub(crate) before: Pixels,
    pub(crate) after: Pixels,
}

/// A well's rows: how many, the height of a plain row, and the few rows
/// taller than that (a row asking to confirm a cancellation), by index.
/// Where a row sits is arithmetic, so finding the window reads none of the
/// rows outside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Rows {
    pub(crate) count: usize,
    pub(crate) line: Pixels,
    pub(crate) tall: Vec<(usize, Pixels)>,
}

impl Rows {
    pub(crate) fn new(count: usize, line: Pixels, mut tall: Vec<(usize, Pixels)>) -> Self {
        tall.retain(|&(index, _)| index < count);
        tall.sort_by_key(|&(index, _)| index);
        tall.dedup_by_key(|&mut (index, _)| index);
        Self { count, line, tall }
    }

    /// Row `index`'s height.
    pub(crate) fn pitch(&self, index: usize) -> Pixels {
        self.line
            + self
                .tall
                .iter()
                .find(|&&(at, _)| at == index)
                .map_or(px(0.), |&(_, extra)| extra)
    }

    /// Where row `index` starts below the body's padding, gaps included.
    fn top(&self, index: usize) -> Pixels {
        let extra = self
            .tall
            .iter()
            .take_while(|&&(at, _)| at < index)
            .fold(px(0.), |sum, &(_, extra)| sum + extra);
        (self.line + GAP) * index as f32 + extra
    }

    /// The height of all rows with their gaps and the padding.
    pub(crate) fn content_height(&self) -> Pixels {
        if self.count == 0 {
            return PAD * 2.;
        }
        PAD * 2. + self.top(self.count) - GAP
    }

    /// The body's height: its content, capped at [`BODY_MAX`].
    pub(crate) fn body_height(&self) -> Pixels {
        self.content_height().min(BODY_MAX)
    }

    /// The first row whose bottom is at or below `y` (padding included).
    fn row_at(&self, y: Pixels) -> usize {
        let (mut low, mut high) = (0, self.count);
        while low < high {
            let middle = (low + high) / 2;
            if PAD + self.top(middle) + self.pitch(middle) < y {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// The rows that meet the window `scrolled` down the body, with a few
    /// more at each end, and the space before and after them. Every row but
    /// the last carries the gap under it, so the spaces count those gaps.
    pub(crate) fn slice(&self, scrolled: Pixels) -> Slice {
        let top = scrolled.max(px(0.));
        let first = self.row_at(top);
        // The first row that starts below the window's bottom.
        let bottom = top + BODY_MAX;
        let (mut low, mut high) = (first, self.count);
        while low < high {
            let middle = (low + high) / 2;
            if PAD + self.top(middle) > bottom {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        let start = first.saturating_sub(OVERSCAN);
        let end = (low + OVERSCAN).min(self.count).max(start);
        let after = if end < self.count {
            self.top(self.count) - self.top(end) - GAP
        } else {
            px(0.)
        };
        Slice {
            rows: start..end,
            before: self.top(start),
            after,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_narrows_at_480_and_drops_the_time() {
        let cases = [
            (px(720.), Grid::Wide, true),
            (px(481.), Grid::Wide, true),
            (px(480.), Grid::Narrow, false),
            (px(372.), Grid::Narrow, false),
        ];
        for (width, grid, time) in cases {
            assert_eq!(Grid::of(width), grid, "{width:?}");
            assert_eq!(grid.shows_time(), time);
        }
        assert_eq!(Grid::Wide.pitch(true, false), ROW);
        assert_eq!(Grid::Narrow.pitch(true, false), TWO_LINES);
        assert_eq!(Grid::Narrow.pitch(false, false), ROW);
        assert_eq!(Grid::Wide.pitch(false, true), ROW + CONFIRM);
    }

    #[test]
    fn the_body_never_grows_past_288() {
        let cases = [
            (1, 46.),
            (4, 160.),
            (7, 274.),
            (8, 288.),
            (18, 288.),
            (200, 288.),
        ];
        for (count, height) in cases {
            let rows = Rows::new(count, ROW, Vec::new());
            assert_eq!(f32::from(rows.body_height()), height, "{count} rows");
        }
    }

    #[test]
    fn only_the_rows_in_the_window_are_drawn() {
        let pitches = Rows::new(200, ROW, Vec::new());
        let top = pitches.slice(px(0.));
        // 288 shows rows 0 to 7 (the eighth starts at 271); two more past it.
        assert_eq!(top.rows, 0..10);
        assert_eq!(top.before, px(0.));
        let scrolled = pitches.slice(px(38. * 100.));
        assert_eq!(scrolled.rows, 97..110);
        assert_eq!(scrolled.before, (ROW + GAP) * 97.);
        // What is drawn and what stands in for it add up to every row.
        let drawn = (ROW + GAP) * scrolled.rows.len() as f32;
        assert_eq!(
            scrolled.before + drawn + scrolled.after + PAD * 2.,
            pitches.content_height()
        );
        let end = pitches.slice(px(1_000_000.));
        assert_eq!(end.rows.end, 200);
        assert!(Rows::default().slice(px(0.)).rows.is_empty());
    }

    /// Every row's height walked one by one: what [`Rows`] must agree with.
    fn walked(pitches: &[Pixels], scrolled: Pixels) -> Slice {
        let top = scrolled.max(px(0.));
        let bottom = top + BODY_MAX;
        let mut first = None;
        let mut end = pitches.len();
        let mut at = PAD;
        for (index, &pitch) in pitches.iter().enumerate() {
            let below = at + pitch;
            if first.is_none() && below >= top {
                first = Some(index);
            }
            if at > bottom {
                end = index;
                break;
            }
            at = below + GAP;
        }
        let start = first.unwrap_or(pitches.len()).saturating_sub(OVERSCAN);
        let end = (end + OVERSCAN).min(pitches.len()).max(start);
        let span = |range: Range<usize>| {
            pitches[range]
                .iter()
                .fold(px(0.), |sum, &pitch| sum + pitch + GAP)
        };
        let after = if end < pitches.len() {
            span(end..pitches.len()) - GAP
        } else {
            px(0.)
        };
        Slice {
            rows: start..end,
            before: span(0..start),
            after,
        }
    }

    #[test]
    fn arithmetic_rows_agree_with_walking_every_row() {
        let tall = vec![(3, CONFIRM), (40, CONFIRM), (41, CONFIRM), (199, CONFIRM)];
        let rows = Rows::new(200, ROW, tall.clone());
        let pitches: Vec<Pixels> = (0..200)
            .map(|index| {
                if tall.iter().any(|&(at, _)| at == index) {
                    ROW + CONFIRM
                } else {
                    ROW
                }
            })
            .collect();
        for scrolled in [0., 1., 37., 150., 1_500., 1_517., 7_000., 7_400., 100_000.] {
            assert_eq!(
                rows.slice(px(scrolled)),
                walked(&pitches, px(scrolled)),
                "{scrolled}"
            );
        }
        for count in [0, 1, 2, 7] {
            let rows = Rows::new(count, ROW, vec![(0, CONFIRM)]);
            let walked: Vec<_> = (0..count)
                .map(|index| if index == 0 { ROW + CONFIRM } else { ROW })
                .collect();
            assert_eq!(rows.slice(px(0.)), self::walked(&walked, px(0.)), "{count}");
        }
    }
}

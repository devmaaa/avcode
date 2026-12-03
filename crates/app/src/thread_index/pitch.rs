//! How tall each row of the sidebar is, decided from the kind of row and
//! its neighbours alone, never by measuring text, so the list stays virtual.
//!
//! The design spaces the list as blocks: a folder's block opens 8 below the
//! etched seam (2 for the first), its header (27) sits 4 above the first
//! thread, root threads (31) are 2 apart, a parent's children (28) sit 2
//! under it and leave 4 below the last one, and a block ends 10 above the
//! next seam. Each row carries the space after it, and a folder header the
//! end of the block above it and the seam, so the rows add up to the design.

use gpui_kit::{Pixels, px};

use super::{Projection, Row};
use crate::theme::scale::sidebar;

/// One row's vertical layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pitch {
    /// Space above the row's line.
    pub(crate) above: Pixels,
    /// The row's line: a folder header, a root thread or a child thread.
    pub(crate) line: Pixels,
    /// Space under the line.
    pub(crate) below: Pixels,
    /// Where the etched seam between two folders starts, from the row's top.
    pub(crate) seam: Option<Pixels>,
    /// How far down the folder guide runs, from the row's top.
    pub(crate) guide: Pixels,
}

impl Pitch {
    pub(crate) fn height(self) -> Pixels {
        self.above + self.line + self.below
    }
}

/// A row as the layout sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Folder,
    Thread { depth: usize },
}

impl Projection {
    /// The kinds of the visible rows, in order.
    pub(crate) fn kinds(&self) -> Vec<Kind> {
        self.visible
            .iter()
            .map(|row| match row {
                Row::Folder(_) => Kind::Folder,
                Row::Thread(index) => Kind::Thread {
                    depth: self.threads.get(*index).map_or(0, |row| row.indent()),
                },
            })
            .collect()
    }
}

/// Every row's layout.
pub(crate) fn pitches(kinds: &[Kind]) -> Vec<Pitch> {
    let last = kinds.len().saturating_sub(1);
    kinds
        .iter()
        .enumerate()
        .map(|(index, &kind)| {
            let mut pitch = pitch(index, kind, kinds.get(index + 1).copied());
            pitch.guide = pitch.height();
            if index == last {
                pitch.below += sidebar::BLOCK_END;
            }
            pitch
        })
        .collect()
}

fn pitch(index: usize, kind: Kind, next: Option<Kind>) -> Pitch {
    let first_above = if index == 0 {
        sidebar::BLOCK_TOP_FIRST
    } else {
        px(0.)
    };
    match kind {
        Kind::Folder => Pitch {
            above: if index == 0 {
                sidebar::BLOCK_TOP_FIRST
            } else {
                sidebar::BLOCK_END + sidebar::SEAM + sidebar::BLOCK_TOP
            },
            line: sidebar::FOLDER,
            below: if matches!(next, Some(Kind::Thread { .. })) {
                sidebar::HEADER_BELOW
            } else {
                px(0.)
            },
            seam: (index > 0).then_some(sidebar::BLOCK_END),
            guide: px(0.),
        },
        Kind::Thread { depth } => Pitch {
            above: first_above,
            line: if depth == 0 {
                sidebar::THREAD
            } else {
                sidebar::CHILD
            },
            below: thread_below(depth, next),
            seam: None,
            guide: px(0.),
        },
    }
}

/// The space after a thread: 2 before its own children, 4 after the last
/// child of a family, and 2 between root threads of one block.
fn thread_below(depth: usize, next: Option<Kind>) -> Pixels {
    match next {
        Some(Kind::Thread { depth: next }) if next > depth => sidebar::KIDS_TOP,
        Some(Kind::Thread { depth: next }) => {
            let family_ends = if depth > 0 && next < depth {
                sidebar::KIDS_BOTTOM
            } else {
                px(0.)
            };
            let gap = if next == 0 { sidebar::ROW_GAP } else { px(0.) };
            family_ends + gap
        }
        Some(Kind::Folder) | None if depth > 0 => sidebar::KIDS_BOTTOM,
        Some(Kind::Folder) | None => px(0.),
    }
}

/// The offset of each row's top from the list's top, and the list's height.
pub(crate) fn offsets(pitches: &[Pitch]) -> (Vec<Pixels>, Pixels) {
    let mut top = px(0.);
    let tops = pitches
        .iter()
        .map(|pitch| {
            let at = top;
            top += pitch.height();
            at
        })
        .collect();
    (tops, top)
}

/// The row under `offset` (from the list's top).
pub(crate) fn row_at(pitches: &[Pitch], offset: Pixels) -> Option<usize> {
    let mut top = px(0.);
    for (index, pitch) in pitches.iter().enumerate() {
        top += pitch.height();
        if offset < top {
            return Some(index);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: Kind = Kind::Thread { depth: 0 };
    const CHILD: Kind = Kind::Thread { depth: 1 };

    fn heights(kinds: &[Kind]) -> Vec<f32> {
        pitches(kinds)
            .into_iter()
            .map(|pitch| f32::from(pitch.height()))
            .collect()
    }

    fn tops(kinds: &[Kind]) -> Vec<f32> {
        let pitches = pitches(kinds);
        offsets(&pitches)
            .0
            .into_iter()
            .zip(&pitches)
            .map(|(top, pitch)| f32::from(top + pitch.above))
            .collect()
    }

    #[test]
    fn the_designs_two_folders_land_where_the_design_puts_them() {
        // The design's list starts at 163: header 165, rows 196, children
        // 229 and 257 (28 each, 2 under their parent and 4 + 2 above the
        // next root), rows 291 and 324, seam 365, header 375, rows 406, 439.
        let kinds = [
            Kind::Folder,
            ROOT,
            CHILD,
            CHILD,
            ROOT,
            ROOT,
            Kind::Folder,
            ROOT,
            ROOT,
        ];
        let lines: Vec<f32> = tops(&kinds).into_iter().map(|top| top + 163.).collect();
        assert_eq!(
            lines,
            [165., 196., 229., 257., 291., 324., 375., 406., 439.]
        );
        let seam = pitches(&kinds)[6].seam.map(f32::from);
        assert_eq!(seam, Some(10.));
        assert_eq!(heights(&kinds)[8], 31. + 10.);
    }

    #[test]
    fn each_kind_of_row_has_its_space() {
        let cases: &[(&[Kind], &[f32])] = &[
            // A folder alone, folded or empty: its line and the block's end.
            (&[Kind::Folder], &[2. + 27. + 10.]),
            // Two folded folders: the second carries the end, seam and top.
            (&[Kind::Folder, Kind::Folder], &[29., 20. + 27. + 10.]),
            // A folder whose only thread is open: no gap after the thread.
            (&[Kind::Folder, ROOT, Kind::Folder], &[33., 31., 57.]),
            // A parent's last child before the next folder keeps its 4.
            (
                &[Kind::Folder, ROOT, CHILD, Kind::Folder],
                &[33., 33., 32., 57.],
            ),
            // One flat list: 2 above the first line, 2 between lines.
            (&[ROOT, ROOT, ROOT], &[35., 33., 41.]),
            // A grandchild: the family of the child ends, then its parent's.
            (
                &[ROOT, CHILD, Kind::Thread { depth: 2 }, ROOT],
                &[35., 30., 34., 41.],
            ),
        ];
        for (kinds, expected) in cases {
            assert_eq!(heights(kinds), *expected, "{kinds:?}");
        }
    }

    #[test]
    fn the_guide_stops_where_the_block_ends() {
        let pitches = pitches(&[Kind::Folder, ROOT, ROOT]);
        assert_eq!(pitches[1].guide, pitches[1].height());
        assert_eq!(f32::from(pitches[2].guide), 31.);
        assert_eq!(f32::from(pitches[2].height()), 41.);
    }

    #[test]
    fn a_position_finds_its_row() {
        let pitches = pitches(&[Kind::Folder, ROOT, ROOT]);
        assert_eq!(row_at(&pitches, px(0.)), Some(0));
        assert_eq!(row_at(&pitches, px(32.9)), Some(0));
        assert_eq!(row_at(&pitches, px(33.)), Some(1));
        assert_eq!(row_at(&pitches, px(500.)), None);
        assert_eq!(f32::from(offsets(&pitches).1), 33. + 33. + 41.);
    }
}

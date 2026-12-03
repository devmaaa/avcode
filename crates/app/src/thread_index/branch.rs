//! Where a child row's connector turns: the last child of a parent draws a
//! curve that ends (╰), any other child's line runs on to the next sibling.

use super::{Projection, Row};

impl Projection {
    /// Whether the visible thread row at `index` is the last of its siblings.
    pub(crate) fn last_sibling(&self, index: usize) -> bool {
        let depth = |row: &Row| match row {
            Row::Thread(thread) => self.threads.get(*thread).map(|row| row.depth),
            Row::Folder(_) => None,
        };
        let Some(own) = self.visible.get(index).and_then(depth) else {
            return true;
        };
        last_sibling(own, self.visible.iter().skip(index + 1).map(depth))
    }
}

/// The first following row at the same depth or shallower decides: the same
/// depth is a sibling, anything shallower (or a folder) ends the family.
fn last_sibling(depth: usize, following: impl Iterator<Item = Option<usize>>) -> bool {
    for next in following {
        match next {
            Some(next) if next > depth => {}
            Some(next) => return next < depth,
            None => return true,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::last_sibling;

    #[test]
    fn decides_by_the_next_row_at_or_above_the_depth() {
        let cases: &[(usize, &[Option<usize>], bool)] = &[
            (1, &[], true),
            (1, &[Some(1)], false),
            (1, &[Some(2), Some(2), Some(1)], false),
            (1, &[Some(2), Some(0)], true),
            (1, &[None, Some(1)], true),
            (2, &[Some(3), Some(1)], true),
        ];
        for &(depth, following, last) in cases {
            assert_eq!(
                last_sibling(depth, following.iter().copied()),
                last,
                "depth {depth}, following {following:?}"
            );
        }
    }
}

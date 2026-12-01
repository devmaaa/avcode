//! Bounded Myers alignment over exact line identities.

use std::collections::BTreeMap;

use super::{Kind, Line};

const MAX_DISTANCE: usize = 256;
const MAX_STEPS: usize = 2_000_000;

/// Interning costs O(bytes × log(lines + 1)) time and O(lines) space.
/// Myers then visits at most MAX_STEPS positions and stores O(MAX_DISTANCE²)
/// diagonals. These bounds do not depend on a wall clock or line length.
pub(super) fn middle<'a>(old: &[&'a str], new: &[&'a str], result: &mut Vec<Line<'a>>) -> bool {
    if !old.is_empty() && !new.is_empty() {
        let mut ids = BTreeMap::new();
        let mut intern = |&line| {
            let next = ids.len();
            *ids.entry(line).or_insert(next)
        };
        let old_ids: Vec<_> = old.iter().map(&mut intern).collect();
        let new_ids: Vec<_> = new.iter().map(intern).collect();
        if let Some(trace) = search(&old_ids, &new_ids) {
            append_edits(&trace, old, new, result);
            return true;
        }
    }

    // Still reconstructs the exact two sides. The caller labels this middle
    // as a block replacement when fine alignment runs out of work.
    result.extend(old.iter().map(|&text| Line::new(Kind::Remove, text)));
    result.extend(new.iter().map(|&text| Line::new(Kind::Add, text)));
    old.is_empty() || new.is_empty()
}

fn search(old: &[usize], new: &[usize]) -> Option<Vec<Vec<usize>>> {
    let mut trace: Vec<Vec<usize>> = Vec::new();
    let mut steps = MAX_STEPS;
    for distance in 0..=MAX_DISTANCE {
        let mut frontier = Vec::with_capacity(distance + 1);
        for lane in 0..=distance {
            // A lane counts deletions among `distance` moves. Its diagonal
            // is deletions minus insertions, or 2 * lane - distance.
            let mut x = trace
                .last()
                .map_or(0, |previous| previous_x(previous, lane).0);
            let mut y = (x + distance).checked_sub(2 * lane)?;
            steps = steps.checked_sub(1)?;
            while old.get(x).zip(new.get(y)).is_some_and(|(a, b)| a == b) {
                steps = steps.checked_sub(1)?;
                x += 1;
                y += 1;
            }
            frontier.push(x);
            if x == old.len() && y == new.len() {
                trace.push(frontier);
                return Some(trace);
            }
        }
        trace.push(frontier);
    }
    None
}

/// Returns the predecessor's x after taking a step, and its lane. Ties
/// favor consuming an old line during backtracking.
fn previous_x(previous: &[usize], lane: usize) -> (usize, usize) {
    if let Some(&x) = previous.get(lane)
        && (lane == 0 || previous[lane - 1] < x)
    {
        (x, lane)
    } else {
        (previous[lane - 1] + 1, lane - 1)
    }
}

fn append_edits<'a>(
    trace: &[Vec<usize>],
    old: &[&'a str],
    new: &[&'a str],
    result: &mut Vec<Line<'a>>,
) {
    let (mut x, mut y) = (old.len(), new.len());
    let mut lane = (trace.len() - 1 + x - y) / 2;
    let start = result.len();
    for (distance, frontier) in trace[..trace.len() - 1].iter().enumerate().rev() {
        let (_, predecessor) = previous_x(frontier, lane);
        let old_x = frontier[predecessor];
        let old_y = old_x + distance - 2 * predecessor;
        while x > old_x && y > old_y {
            x -= 1;
            y -= 1;
            result.push(Line::new(Kind::Context, old[x]));
        }
        if lane == predecessor {
            y -= 1;
            result.push(Line::new(Kind::Add, new[y]));
        } else {
            x -= 1;
            result.push(Line::new(Kind::Remove, old[x]));
        }
        lane = predecessor;
    }
    result.extend(
        old[..x]
            .iter()
            .rev()
            .map(|&text| Line::new(Kind::Context, text)),
    );
    result[start..].reverse();
}

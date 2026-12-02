//! Byte-exact line changes for a tool call's before and after text.

mod align;
mod context;
pub(super) mod context_view;
mod handover;
#[cfg(feature = "snapshots")]
pub(crate) use handover::{STEP_BYTES, snapshot_steps};
mod patch;
pub(super) mod presentation;
pub(super) mod preview;
#[cfg(test)]
mod regressions;
#[cfg(all(test, feature = "snapshots"))]
mod view_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Context,
    Remove,
    Add,
}

impl Kind {
    fn marker(self) -> char {
        match self {
            Self::Context => ' ',
            Self::Remove => '-',
            Self::Add => '+',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line<'a> {
    kind: Kind,
    text: &'a str,
}

impl<'a> Line<'a> {
    fn new(kind: Kind, text: &'a str) -> Self {
        Self { kind, text }
    }
}

struct Alignment<'a> {
    rows: Vec<Line<'a>>,
    exact: bool,
}

fn align<'a>(before: &'a str, after: &'a str) -> Alignment<'a> {
    let old: Vec<_> = before.split_inclusive('\n').collect();
    let new: Vec<_> = after.split_inclusive('\n').collect();
    let (prefix, suffix) = common_ends(&old, &new);
    let mut rows = Vec::with_capacity(old.len().max(new.len()));
    rows.extend(
        old[..prefix]
            .iter()
            .map(|&text| Line::new(Kind::Context, text)),
    );
    let exact = align::middle(
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
        &mut rows,
    );
    rows.extend(
        old[old.len() - suffix..]
            .iter()
            .map(|&text| Line::new(Kind::Context, text)),
    );
    Alignment { rows, exact }
}

fn common_ends(old: &[&str], new: &[&str]) -> (usize, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, suffix)
}

// The thread Markdown exporter currently consumes the body. Keep its
// existing entry point while the card uses the full patch.
pub(crate) fn lines<'a>(before: &'a str, after: &'a str) -> Vec<(char, &'a str)> {
    align(before, after)
        .rows
        .into_iter()
        .map(|line| (line.kind.marker(), line.text))
        .collect()
}

pub(crate) fn patch_body(lines: &[(char, &str)]) -> String {
    let mut patch = String::new();
    for &(marker, text) in lines {
        patch::write_line(&mut patch, marker, text);
    }
    patch
}

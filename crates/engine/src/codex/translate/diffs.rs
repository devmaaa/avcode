//! Represents the changes Codex reports without reading any files on disk.

use avcode_events::{Diff, DiffOperation, Location, ToolCallContent};
use serde_json::Value;

use super::super::protocol::identity;
use super::field;
use super::tools::location;

pub(super) fn changes(changes: &Value) -> (Vec<ToolCallContent>, Vec<Location>) {
    let content = changes
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(file_diffs)
        .collect();
    (content, locations(changes))
}

pub(super) fn locations(changes: &Value) -> Vec<Location> {
    changes
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(change_locations)
        .collect()
}

fn change_locations(change: &Value) -> Vec<Location> {
    let mut locations = Vec::new();
    if let Some(path) = identity(change, "path") {
        if change["kind"]["type"] == "update"
            && let Some(patch) = change["diff"].as_str()
        {
            locations.extend(
                patch
                    .lines()
                    .filter_map(hunk_header)
                    .map(|(old, new)| Location {
                        path: path.to_owned(),
                        line: Some(if new.count == 0 { old.start } else { new.start }),
                    }),
            );
        }
        if locations.is_empty() {
            locations.push(location(path));
        }
    }
    if let Some(path) = identity(&change["kind"], "move_path") {
        locations.push(location(path));
    }
    locations
}

struct Range {
    start: u32,
    count: u32,
}

fn hunk_header(line: &str) -> Option<(Range, Range)> {
    let mut ranges = line.strip_prefix("@@ -")?.split_ascii_whitespace();
    let old = hunk_range(ranges.next()?)?;
    let new = hunk_range(ranges.next()?.strip_prefix('+')?)?;
    (ranges.next()? == "@@").then_some((old, new))
}

fn hunk_range(range: &str) -> Option<Range> {
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    Some(Range {
        start: start.parse().ok()?,
        count: count.parse().ok()?,
    })
}

pub(super) fn raw_patch(changes: &Value) -> Option<String> {
    changes.as_array().map(|_| changes.to_string())
}

pub(super) fn approval_paths(changes: &Value) -> Option<Vec<String>> {
    let changes = changes.as_array()?.iter();
    if changes.len() == 0 {
        return None;
    }
    let mut paths = Vec::new();
    for change in changes {
        if !super::super::approval::contract::patch_shape(change) {
            return None;
        }
        paths.push(identity(change, "path")?.to_owned());
        let kind = &change["kind"];
        match field(kind, "type") {
            "update" if !kind["move_path"].is_null() => {
                paths.push(identity(kind, "move_path")?.into());
            }
            "add" | "delete" | "update" => {}
            _ => return None,
        }
    }
    Some(paths)
}

fn file_diffs(change: &Value) -> Vec<ToolCallContent> {
    let (Some(path), Some(patch)) = (identity(change, "path"), change["diff"].as_str()) else {
        return Vec::new();
    };
    let kind = &change["kind"];
    let (path, operation) = match field(kind, "type") {
        "add" => (path, DiffOperation::Created),
        "delete" => (path, DiffOperation::Deleted),
        "update" => identity(kind, "move_path").map_or((path, DiffOperation::Modified), |to| {
            (
                to,
                DiffOperation::Renamed {
                    from_path: path.to_owned(),
                },
            )
        }),
        _ => (path, DiffOperation::Unknown),
    };
    if matches!(
        operation,
        DiffOperation::Modified | DiffOperation::Renamed { .. }
    ) && patch.lines().any(|line| {
        line == "GIT binary patch"
            || (line.starts_with("Binary files ") && line.ends_with(" differ"))
    }) {
        return vec![ToolCallContent::BinaryDiff {
            path: path.to_owned(),
            operation: Some(operation),
            old_size_bytes: None,
            new_size_bytes: None,
        }];
    }
    let diff = |old_text, new_text, unified_patch| {
        ToolCallContent::Diff(Diff {
            path: path.to_owned(),
            old_text,
            new_text,
            operation: Some(operation.clone()),
            unified_patch,
        })
    };
    match operation {
        DiffOperation::Created => vec![diff(None, patch.to_owned(), None)],
        DiffOperation::Deleted => vec![diff(Some(patch.to_owned()), String::new(), None)],
        _ => {
            let hunks = hunks(patch);
            if hunks.is_empty() {
                return vec![diff(
                    Some(String::new()),
                    String::new(),
                    Some(patch.to_owned()),
                )];
            }
            hunks
                .into_iter()
                .map(|hunk| diff(Some(hunk.old), hunk.new, Some(hunk.patch)))
                .collect()
        }
    }
}

#[derive(Default)]
struct Hunk {
    old: String,
    new: String,
    patch: String,
    remaining: (u32, u32),
    previous: (bool, bool),
    invalid: bool,
}

fn hunks(patch: &str) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    let mut current: Option<Hunk> = None;
    for line in patch.split_inclusive('\n') {
        if let Some((old, new)) = hunk_header(line) {
            if let Some(hunk) = current.take().filter(Hunk::complete) {
                hunks.push(hunk);
            }
            current = Some(Hunk {
                remaining: (old.count, new.count),
                patch: line.to_owned(),
                ..Hunk::default()
            });
        } else if let Some(hunk) = &mut current {
            hunk.push(line);
        }
    }
    hunks.extend(current.filter(Hunk::complete));
    hunks
}

impl Hunk {
    fn complete(&self) -> bool {
        !self.invalid && self.remaining == (0, 0)
    }

    fn push(&mut self, line: &str) {
        let previous = std::mem::take(&mut self.previous);
        if line.trim_end_matches(['\r', '\n']) == "\\ No newline at end of file" {
            self.patch.push_str(line);
            remove_newline(&mut self.old, previous.0);
            remove_newline(&mut self.new, previous.1);
            return;
        }
        if self.invalid || self.complete() {
            return;
        }
        let Some(prefix @ (b' ' | b'-' | b'+')) = line.as_bytes().first().copied() else {
            self.invalid = true;
            return;
        };
        self.previous = (prefix != b'+', prefix != b'-');
        self.patch.push_str(line);
        if self.previous.0 {
            self.invalid |= !append_line(&mut self.old, &mut self.remaining.0, &line[1..]);
        }
        if self.previous.1 {
            self.invalid |= !append_line(&mut self.new, &mut self.remaining.1, &line[1..]);
        }
    }
}

fn append_line(side: &mut String, remaining: &mut u32, line: &str) -> bool {
    if *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    side.push_str(line);
    true
}

fn remove_newline(text: &mut String, affected: bool) {
    if affected && text.ends_with('\n') {
        text.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retains_disjoint_hunk_locations_and_each_sides_own_line_endings() {
        let patch = concat!(
            "--- a/x\n+++ b/x\n@@ -4 +4 @@\n-old\r\n+new\r\n",
            "@@ -60 +59,0 @@\n-last\n\\ No newline at end of file\n",
            "--- trailing metadata\n+++ trailing metadata\n",
        );
        let raw = json!([
            {"path":"x","kind":{"type":"update"},"diff":patch},
            {"path":"empty.txt","kind":{"type":"add"},"diff":""},
            {"path":"deleted.txt","kind":{"type":"delete"},"diff":"no final newline"},
        ]);
        let (content, locations) = changes(&raw);
        assert_eq!(
            locations
                .into_iter()
                .filter_map(|location| location.line)
                .collect::<Vec<_>>(),
            [4, 60]
        );
        let sides: Vec<_> = content
            .iter()
            .filter_map(|entry| match entry {
                ToolCallContent::Diff(diff) => Some((
                    diff.path.as_str(),
                    diff.old_text.as_deref(),
                    diff.new_text.as_str(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            sides,
            [
                ("x", Some("old\r\n"), "new\r\n"),
                ("x", Some("last"), ""),
                ("empty.txt", None, ""),
                ("deleted.txt", Some("no final newline"), ""),
            ]
        );
        assert_eq!(
            serde_json::from_str::<Value>(&raw_patch(&raw).unwrap()).unwrap(),
            raw
        );
    }

    #[test]
    fn treats_eof_markers_independently_and_leaves_an_incomplete_hunk_in_the_raw_patch() {
        let patch = concat!(
            "@@ -1 +1 @@\n-old\r\n\\ No newline at end of file\n",
            "+new\n\\ No newline at end of file\n",
            "@@ -50,2 +50,2 @@\n-absent context\n+incomplete\n",
        );
        let hunks = hunks(patch);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].old, "old\r");
        assert_eq!(hunks[0].new, "new");
    }

    #[test]
    fn keeps_patch_coordinates_and_eof_marker_with_the_reported_rename() {
        let patch = "@@ -40 +42 @@\n-old\n+new\n\\ No newline at end of file\n";
        let (content, _) = changes(&json!([
            {"path":"old","kind":{"type":"update","move_path":"new"},"diff":patch}
        ]));
        assert_eq!(
            serde_json::to_value(&content[0]).unwrap(),
            json!({"type":"diff","path":"new","old_text":"old\n","new_text":"new",
                   "operation":{"type":"renamed","from_path":"old"},"unified_patch":patch})
        );
    }

    #[test]
    fn represents_a_binary_patch_without_inventing_text() {
        let (content, _) = changes(&json!([
            {"path":"image.png","kind":{"type":"update"},"diff":"Binary files a/image.png and b/image.png differ\n"}
        ]));
        assert_eq!(
            serde_json::to_value(content).unwrap(),
            json!([{"type":"binary_diff","path":"image.png","operation":{"type":"modified"}}])
        );
    }
}

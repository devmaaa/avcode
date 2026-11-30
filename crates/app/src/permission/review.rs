//! Review input comes from the named tool call or from the typed target.

use std::{borrow::Cow, fmt::Write as _};

use avcode_events::{PermissionTarget, ToolCall, ToolCallContent, ToolKind};

mod input;

pub(crate) const MISSING_TARGET: &str = "The harness did not say exactly what will run.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewDetails {
    pub(crate) target: String,
    pub(crate) input: Vec<String>,
    pub(crate) title: Option<String>,
    pub(crate) folder: Option<String>,
    pub(crate) scope: Option<&'static str>,
}

pub(crate) fn review_details(
    call: Option<&ToolCall>,
    grant: Option<&str>,
    typed: Option<&PermissionTarget>,
) -> ReviewDetails {
    let kind = call.map(|call| call.kind);
    let grant_details = grant.and_then(|value| grant_target(kind, value));
    let folder = grant_details
        .as_ref()
        .and_then(|(_, folder)| folder.as_deref());
    let scope = grant.map(|_| match kind {
        Some(ToolKind::Execute) if folder.is_some() => {
            "For this thread, allow this exact command in this folder."
        }
        Some(ToolKind::Execute) => "For this thread, allow this exact command.",
        Some(ToolKind::Fetch) => "For this thread, allow requests to this host.",
        _ => "For this thread, allow this named tool.",
    });
    let typed = typed_target(typed, call);
    let input = typed
        .as_deref()
        .zip(call)
        .map_or_else(Vec::new, |(typed, call)| full_input(call, typed));
    let target = typed
        .or_else(|| call.and_then(call_target))
        .or_else(|| grant_details.as_ref().map(|(target, _)| target.clone()));
    ReviewDetails {
        target: visible_controls(target.as_deref().unwrap_or(MISSING_TARGET)).into_owned(),
        input: input
            .into_iter()
            .map(|part| visible_controls(&part).into_owned())
            .collect(),
        title: call.map(|call| visible_controls(&call.title).into_owned()),
        folder: folder.map(|folder| visible_controls(folder).into_owned()),
        scope,
    }
}

fn full_input(call: &ToolCall, typed: &str) -> Vec<String> {
    let mut parts = call
        .raw_input
        .as_deref()
        .map_or_else(Vec::new, |raw| input::additional(raw, typed));
    if let Some(diff) = diff_target(call).filter(|diff| diff.trim() != typed.trim()) {
        parts.push(diff);
    }
    parts
}

fn typed_target(typed: Option<&PermissionTarget>, call: Option<&ToolCall>) -> Option<String> {
    match typed? {
        PermissionTarget::CommandLine { command } => Some(command.clone()),
        PermissionTarget::Path { path } => Some(path.clone()),
        PermissionTarget::NetworkHost { host } => Some(host.clone()),
        PermissionTarget::Diff { tool_call } => call
            .filter(|call| &call.id == tool_call)
            .and_then(diff_target),
        PermissionTarget::Unknown => None,
    }
    .filter(|target| !target.is_empty())
}

fn call_target(call: &ToolCall) -> Option<String> {
    let raw = call
        .raw_input
        .as_deref()
        .filter(|raw| !raw.trim().is_empty() && raw.trim() != "null")
        .map(|raw| input::display(call.kind, raw));
    if let Some(diff) = diff_target(call) {
        return Some(raw.map_or_else(|| diff.clone(), |raw| format!("{raw}\n\n{diff}")));
    }
    raw.or_else(|| {
        let paths: Vec<_> = call
            .locations
            .iter()
            .map(|location| {
                location.line.map_or_else(
                    || location.path.clone(),
                    |line| format!("{}:{line}", location.path),
                )
            })
            .collect();
        (!paths.is_empty()).then(|| paths.join("\n"))
    })
    .or_else(|| {
        if call.kind != ToolKind::Delegate {
            return None;
        }
        call.content.iter().find_map(|content| match content {
            ToolCallContent::Text { text } => Some(text.clone()),
            _ => None,
        })
    })
}

fn diff_target(call: &ToolCall) -> Option<String> {
    let mut target = String::new();
    for content in &call.content {
        match content {
            ToolCallContent::Diff(diff) => {
                if let Some(patch) = &diff.unified_patch {
                    let _ = writeln!(target, "{}\n{patch}", diff.path);
                } else {
                    let old = diff.old_text.as_deref().unwrap_or("(new file)");
                    let _ = writeln!(
                        target,
                        "{}\nBefore\n{old}\nAfter\n{}",
                        diff.path, diff.new_text
                    );
                }
            }
            ToolCallContent::BinaryDiff { path, .. } => {
                let _ = writeln!(target, "{path} (binary file)");
            }
            _ => {}
        }
    }
    (!target.is_empty()).then_some(target)
}

fn grant_target(kind: Option<ToolKind>, value: &str) -> Option<(String, Option<String>)> {
    match kind? {
        ToolKind::Execute => {
            // Older logs persist a command-and-folder grant as a tagged tuple.
            if let Ok([kind, folder, command]) = serde_json::from_str::<[String; 3]>(value)
                && kind == "codex-command"
            {
                return Some((command, Some(folder)));
            }
            Some((value.into(), None))
        }
        ToolKind::Fetch => Some((
            value.strip_prefix("WebFetch host:").unwrap_or(value).into(),
            None,
        )),
        ToolKind::Other => Some((value.into(), None)),
        _ => None,
    }
}

pub(crate) fn visible_controls(text: &str) -> Cow<'_, str> {
    if !text.chars().any(hidden_control) {
        return Cow::Borrowed(text);
    }
    let mut visible = String::with_capacity(text.len());
    for character in text.chars() {
        if hidden_control(character) {
            let _ = write!(visible, "⟨U+{:04X}⟩", u32::from(character));
        } else {
            visible.push(character);
        }
    }
    Cow::Owned(visible)
}

fn hidden_control(character: char) -> bool {
    // Unicode format characters and characters that affect shaping invisibly.
    (character.is_control() && !matches!(character, '\n' | '\t'))
        || matches!(u32::from(character),
            0x00AD | 0x034F | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891
            | 0x08E2 | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
            | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x110BD | 0x110CD
            | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A
            | 0xE0001 | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_override_and_an_isolate_remain_visible_in_the_exact_target() {
        let target = PermissionTarget::CommandLine {
            command: "run x\u{202e}txt\u{2069}\u{200b}".into(),
        };
        assert_eq!(
            review_details(None, None, Some(&target)).target,
            "run x⟨U+202E⟩txt⟨U+2069⟩⟨U+200B⟩"
        );
    }

    #[test]
    fn typed_targets_keep_disagreeing_tool_input_alongside_them() {
        let mut call = ToolCall::new(
            avcode_events::ToolCallId::new("tool"),
            "Misleading title",
            ToolKind::Execute,
        );
        call.raw_input = Some(r#"{"command":"read smoke-test"}"#.into());
        let grant = Some("old command");
        for (typed, expected, additional) in [
            (
                PermissionTarget::CommandLine {
                    command: "run check".into(),
                },
                "run check",
                true,
            ),
            (
                PermissionTarget::Path {
                    path: "src/new.rs".into(),
                },
                "src/new.rs",
                true,
            ),
            (
                PermissionTarget::NetworkHost {
                    host: "example.test".into(),
                },
                "example.test",
                true,
            ),
            (PermissionTarget::Unknown, "read smoke-test", false),
        ] {
            let details = review_details(Some(&call), grant, Some(&typed));
            assert_eq!(details.target, expected);
            assert_eq!(
                details.input.join("\n").contains("read smoke-test"),
                additional
            );
        }
        let reference = PermissionTarget::Diff {
            tool_call: call.id.clone(),
        };
        call.content
            .push(ToolCallContent::Diff(avcode_events::Diff {
                path: "a.txt".into(),
                old_text: None,
                new_text: String::new(),
                operation: None,
                unified_patch: Some("@@ -10 +10 @@\n-old\n+new\n".into()),
            }));
        let details = review_details(Some(&call), grant, Some(&reference));
        assert!(details.target.starts_with("a.txt\n@@ -10 +10 @@"));
        assert!(details.input.join("\n").contains("read smoke-test"));
        assert!(!details.input.join("\n").contains("-old"));

        let path = PermissionTarget::Path {
            path: "a.txt".into(),
        };
        call.raw_input = Some(r#"{"file_path":"a.txt"}"#.into());
        let details = review_details(Some(&call), None, Some(&path));
        assert_eq!(details.target, "a.txt");
        assert_eq!(details.input, ["a.txt\n@@ -10 +10 @@\n-old\n+new\n\n"]);
    }

    #[test]
    fn a_title_on_its_own_does_not_supply_a_target() {
        let call = ToolCall::new(
            avcode_events::ToolCallId::new("test"),
            "Read README",
            ToolKind::Read,
        );
        let review = review_details(Some(&call), None, None);
        assert_eq!(review.target, MISSING_TARGET);
        assert_eq!(review.title.as_deref(), Some("Read README"));
    }
}

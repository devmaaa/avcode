//! Review input comes from the named tool call or from the typed target.

use std::{borrow::Cow, fmt::Write as _, ops::Range};

use avcode_events::{PermissionTarget, ToolCall, ToolCallContent};

mod input;
#[cfg(test)]
mod prose_tests;

pub(crate) const MISSING_TARGET: &str = "The harness did not say exactly what will run.";

/// Byte ranges of review text known to be prose or file content: the old
/// and new text of a file edit, which nothing executes or resolves as a
/// name. Only `diff_target` declares them. Every other field — a command,
/// its arguments, a path, a host, a folder, a tool name, a delegated
/// assignment, raw input, tool text, and any kind added later — has none,
/// so it is read as executed text, where no look-alike goes unmarked.
pub(crate) type Prose = Vec<Range<usize>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewDetails {
    pub(crate) target: String,
    pub(crate) target_prose: Prose,
    pub(crate) input: Vec<String>,
    /// For each part of `input`, its prose ranges; a missing entry has none.
    pub(crate) input_prose: Vec<Prose>,
    pub(crate) launch: Option<LaunchContext>,
    pub(crate) title: Option<String>,
    pub(crate) requester: Option<String>,
    pub(crate) folder: Option<String>,
    pub(crate) scope: Option<String>,
    /// Part of the call's input or proposed change was left out of its log
    /// entry for size, so the review cannot show all of it: the words for
    /// why Allow is off.
    pub(crate) withheld: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaunchContext {
    pub(crate) summary: String,
    pub(crate) narrowing: Option<String>,
    pub(crate) folder: Option<String>,
}

/// While the saved rest of the input is read back.
pub(crate) const WITHHELD_LOADING: &str = "Loading the rest of this request. Allow waits \
     until all of it is shown; you can deny it now.";
/// A withheld part that was never saved, or could not be read back.
pub(crate) const WITHHELD_UNAVAILABLE: &str = "Part of this request was too large to keep, \
     so not all of it can be shown. It can't be allowed; you can deny it, or Stop ends the turn.";
/// On Needs you, which shows only what the log entry kept.
pub(crate) const WITHHELD_OPEN_THREAD: &str = "Part of this request is too large to show \
     here. Open the thread to see all of it before allowing; you can deny it here.";

/// Whether the log left out part of what the call will do: raw input or
/// structured content over the inline budget. Allowing such a request
/// would allow something the person cannot see.
pub(crate) fn input_withheld(call: &ToolCall) -> bool {
    call.payload.raw_input_bytes.is_some()
        || call.payload.raw_input_at.is_some()
        || call.payload.content_at.is_some()
        || call
            .content
            .iter()
            .any(|content| matches!(content, ToolCallContent::Truncated { .. }))
}

pub(crate) fn review_details(
    call: Option<&ToolCall>,
    grant: Option<&str>,
    typed: Option<&PermissionTarget>,
) -> ReviewDetails {
    let grant_details = grant.map(super::grant::scope);
    let folder = grant_details
        .as_ref()
        .and_then(|scope| scope.folder.as_deref());
    let scope = grant_details.as_ref().map(|scope| scope.words(0));
    let typed = typed_target(typed, call);
    let input = call.map_or_else(Vec::new, |call| {
        full_input(call, typed.as_ref().map(|(typed, _)| typed.as_str()))
    });
    let (target, target_prose) = typed
        .or_else(|| call.and_then(call_target))
        .or_else(|| {
            grant_details
                .as_ref()
                .map(|scope| (scope.subject.clone(), Prose::new()))
        })
        .unwrap_or_else(|| (MISSING_TARGET.to_owned(), Prose::new()));
    let (input, input_prose) = input.into_iter().unzip();
    ReviewDetails {
        target,
        target_prose,
        input,
        input_prose,
        launch: None,
        title: call.map(|call| visible_label(&call.title).into_owned()),
        requester: None,
        folder: folder.map(|folder| visible_controls(folder).into_owned()),
        scope,
        withheld: None,
    }
}

fn full_input(call: &ToolCall, typed: Option<&str>) -> Vec<(String, Prose)> {
    let executed = |part| (part, Prose::new());
    let mut parts = Vec::new();
    if let Some(typed) = typed {
        if let Some(raw) = &call.raw_input {
            parts.extend(input::additional(raw, typed).into_iter().map(executed));
        }
        if let Some(diff) = diff_target(call).filter(|(diff, _)| diff.trim() != typed.trim()) {
            parts.push(diff);
        }
    }
    if (typed.is_some() || call.raw_input.is_some() || diff_target_present(call))
        && !call.locations.is_empty()
    {
        parts.extend(
            locations(call)
                .filter(|location| Some(location.as_str()) != typed)
                .map(executed),
        );
    }
    // Tool text has no known meaning: it is read as executed text.
    parts.extend(call.content.iter().filter_map(|content| match content {
        ToolCallContent::Text { text } => Some(executed(text.clone())),
        _ => None,
    }));
    parts
}

fn diff_target_present(call: &ToolCall) -> bool {
    call.content.iter().any(|part| {
        matches!(
            part,
            ToolCallContent::Diff(_) | ToolCallContent::BinaryDiff { .. }
        )
    })
}

fn locations(call: &ToolCall) -> impl Iterator<Item = String> + '_ {
    call.locations.iter().map(|location| {
        location.line.map_or_else(
            || location.path.clone(),
            |line| format!("{}:{line}", location.path),
        )
    })
}

pub(super) fn delegation_details(
    card: &crate::thread::delegation::Delegation,
    grant: Option<&str>,
) -> Option<ReviewDetails> {
    let request = card.request.as_ref()?;
    let mode = card
        .link
        .as_ref()
        .map(|link| link.effective_mode)
        .or(request.effective_mode)
        .unwrap_or(request.requested_mode);
    let harness = crate::conversation::delegation::harness_label(request.selection.harness);
    let mode_label = crate::permission_mode::label(mode);
    let requested = crate::permission_mode::label(request.requested_mode);
    let parent = crate::permission_mode::label(card.parent_mode);
    let narrowing = match request.mode_narrowing {
        Some(avcode_events::PermissionModeCause::Parent) => Some(format!(
            "Narrowed from {requested} because the parent runs in {parent}."
        )),
        Some(avcode_events::PermissionModeCause::Harness) => {
            Some(format!("Narrowed from {requested} for this harness."))
        }
        _ => None,
    };
    let model = visible_controls(&request.selection.model);
    let launch = LaunchContext {
        summary: format!("{harness} · {model} · {mode_label}"),
        narrowing,
        folder: request
            .working_directory
            .as_ref()
            .map(|folder| format!("Folder: {}", visible_controls(folder))),
    };
    Some(ReviewDetails {
        target: request
            .assignment
            .as_deref()
            .unwrap_or(MISSING_TARGET)
            .to_owned(),
        // An assignment is acted on by another agent: executed text.
        target_prose: Prose::new(),
        input: Vec::new(),
        input_prose: Vec::new(),
        launch: Some(launch),
        title: Some(visible_label(&request.title).into_owned()),
        requester: None,
        folder: None,
        scope: grant.map(|key| super::grant::scope(key).words(0)),
        withheld: None,
    })
}

fn typed_target(
    typed: Option<&PermissionTarget>,
    call: Option<&ToolCall>,
) -> Option<(String, Prose)> {
    match typed? {
        PermissionTarget::CommandLine { command } => Some((command.clone(), Prose::new())),
        PermissionTarget::Path { path } => Some((path.clone(), Prose::new())),
        PermissionTarget::NetworkHost { host } => Some((host.clone(), Prose::new())),
        PermissionTarget::Diff { tool_call } => call
            .filter(|call| &call.id == tool_call)
            .and_then(diff_target),
        PermissionTarget::Unknown => None,
    }
    .filter(|(target, _)| !target.is_empty())
}

fn call_target(call: &ToolCall) -> Option<(String, Prose)> {
    let raw = call
        .raw_input
        .as_deref()
        .filter(|raw| !raw.trim().is_empty() && raw.trim() != "null")
        .map(|raw| input::display(call.kind, raw));
    if let Some((diff, prose)) = diff_target(call) {
        let Some(raw) = raw else {
            return Some((diff, prose));
        };
        let shift = raw.len() + 2;
        let prose = prose
            .into_iter()
            .map(|range| range.start + shift..range.end + shift)
            .collect();
        return Some((format!("{raw}\n\n{diff}"), prose));
    }
    raw.or_else(|| {
        let paths: Vec<_> = locations(call).collect();
        (!paths.is_empty()).then(|| paths.join("\n"))
    })
    .map(|target| (target, Prose::new()))
}

/// Append file content and declare it prose. A line break ends a range, so
/// a word never takes a neighbour from the next line.
fn push_prose(target: &mut String, prose: &mut Prose, body: &str) {
    for line in body.split_inclusive('\n') {
        let text = line.strip_suffix('\n').unwrap_or(line);
        let start = target.len();
        target.push_str(text);
        if !text.is_empty() {
            prose.push(start..target.len());
        }
        target.push_str(&line[text.len()..]);
    }
}

/// The edit as text: its paths and headers are executed text, its old and
/// new content (and the body of each patch line after its marker) prose.
fn diff_target(call: &ToolCall) -> Option<(String, Prose)> {
    let mut target = String::new();
    let mut prose = Prose::new();
    for content in &call.content {
        match content {
            ToolCallContent::Diff(diff) => {
                use avcode_events::DiffOperation as Operation;
                match &diff.operation {
                    Some(Operation::Renamed { from_path }) => {
                        let _ = writeln!(target, "Rename {from_path} to {}", diff.path);
                    }
                    Some(Operation::Copied { from_path }) => {
                        let _ = writeln!(target, "Copy {from_path} to {}", diff.path);
                    }
                    Some(Operation::Deleted) => {
                        let _ = writeln!(target, "Delete {}", diff.path);
                    }
                    Some(Operation::Created) => {
                        let _ = writeln!(target, "Create {}", diff.path);
                    }
                    _ => {}
                }
                if let Some(patch) = &diff.unified_patch {
                    let _ = writeln!(target, "{}", diff.path);
                    for line in patch.split_inclusive('\n') {
                        let header = line.starts_with("+++") || line.starts_with("---");
                        match line.strip_prefix(['+', '-', ' ']) {
                            Some(body) if !header => {
                                target.push_str(&line[..1]);
                                push_prose(&mut target, &mut prose, body);
                            }
                            _ => target.push_str(line),
                        }
                    }
                    target.push('\n');
                } else {
                    let _ = writeln!(target, "{}\nBefore", diff.path);
                    match &diff.old_text {
                        Some(old) => push_prose(&mut target, &mut prose, old),
                        None => target.push_str("(new file)"),
                    }
                    target.push_str("\nAfter\n");
                    push_prose(&mut target, &mut prose, &diff.new_text);
                    target.push('\n');
                }
            }
            ToolCallContent::BinaryDiff { path, .. } => {
                let _ = writeln!(target, "{path} (binary file)");
            }
            _ => {}
        }
    }
    (!target.is_empty()).then_some((target, prose))
}

pub(crate) fn visible_controls(text: &str) -> Cow<'_, str> {
    if !text.chars().any(hidden_control) {
        return Cow::Borrowed(text);
    }
    let mut visible = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\t' => visible.push_str("⟨TAB⟩"),
            character if hidden_control(character) => {
                let _ = write!(visible, "⟨U+{:04X}⟩", u32::from(character));
            }
            character => visible.push(character),
        }
    }
    Cow::Owned(visible)
}

/// Keep a joined emoji whole in the labels a person reads. The exact input
/// uses `visible_controls` and always exposes the joiner and selectors.
pub(crate) fn visible_label(text: &str) -> Cow<'_, str> {
    use icu_properties::{CodePointSetData, props::ExtendedPictographic};
    use unicode_segmentation::UnicodeSegmentation as _;

    const JOINER: char = '\u{200d}';
    if !text.contains(JOINER) {
        return visible_controls(text);
    }
    let pictographic = CodePointSetData::new::<ExtendedPictographic>();
    let mut label = String::with_capacity(text.len());
    for grapheme in text.graphemes(true) {
        let joined = grapheme.contains(JOINER)
            && grapheme
                .chars()
                .filter(|&c| pictographic.contains(c))
                .take(2)
                .count()
                == 2;
        for character in grapheme.chars() {
            if hidden_control(character)
                && !(joined && matches!(character, JOINER | '\u{fe0e}' | '\u{fe0f}'))
            {
                if character == '\t' {
                    label.push_str("⟨TAB⟩");
                } else {
                    let _ = write!(label, "⟨U+{:04X}⟩", u32::from(character));
                }
            } else {
                label.push(character);
            }
        }
    }
    Cow::Owned(label)
}

pub(super) fn hidden_control(character: char) -> bool {
    use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory, LineBreak};
    use icu_properties::{CodePointMapData, CodePointSetData};

    const BRAILLE_PATTERN_BLANK: char = '\u{2800}';
    const MUSICAL_SYMBOL_NULL_NOTEHEAD: char = '\u{1d159}';
    if character.is_ascii() {
        return character != '\n' && character.is_ascii_control();
    }
    CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(character)
        || matches!(
            CodePointMapData::<GeneralCategory>::new().get(character),
            GeneralCategory::Control
                | GeneralCategory::Format
                | GeneralCategory::SpaceSeparator
                | GeneralCategory::LineSeparator
                | GeneralCategory::ParagraphSeparator
        )
        // The object replacement character marks a contingent break.
        || CodePointMapData::<LineBreak>::new().get(character) == LineBreak::ContingentBreak
        // Unicode classifies these blank glyphs as ordinary symbols.
        || matches!(character, BRAILLE_PATTERN_BLANK | MUSICAL_SYMBOL_NULL_NOTEHEAD)
}

#[cfg(test)]
mod tests {
    use avcode_events::ToolKind;

    use super::*;

    #[test]
    fn joined_emoji_stay_whole_in_labels_and_exact_input_marks_the_joiner() {
        let label = "Ask 👩🏽‍💻 and 🏳️‍🌈 x\u{200d}y\u{202e}";
        assert_eq!(visible_label(label), "Ask 👩🏽‍💻 and 🏳️‍🌈 x⟨U+200D⟩y⟨U+202E⟩");
        assert!(visible_controls(label).contains("👩🏽⟨U+200D⟩💻"));
        assert_eq!(visible_label("👩‍x"), "👩⟨U+200D⟩x");
    }

    #[test]
    fn an_override_and_an_isolate_remain_visible_in_the_exact_target() {
        let target = PermissionTarget::CommandLine {
            command: "run x\u{202e}txt\u{2069}\u{200b}".into(),
        };
        assert_eq!(
            review_details(None, None, Some(&target)).target,
            "run x\u{202e}txt\u{2069}\u{200b}"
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

#[cfg(test)]
#[test]
fn blank_symbols_and_tabs_stay_visible_in_permission_input() {
    assert_eq!(
        visible_controls("a\u{2800}\u{1d159}\u{3000}\u{205f}\u{fffc}\u{3164}\u{034f}\t b\n"),
        "a⟨U+2800⟩⟨U+1D159⟩⟨U+3000⟩⟨U+205F⟩⟨U+FFFC⟩⟨U+3164⟩⟨U+034F⟩⟨TAB⟩ b\n"
    );
}

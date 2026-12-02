//! Which reviewed text is prose. Only the old and new text of a file edit
//! is; every other field kind is executed text, with no look-alike exempt.

use avcode_events::{Diff, PermissionTarget, ToolCall, ToolCallContent, ToolCallId, ToolKind};

use super::{Prose, review_details};
use crate::permission::selection::Source;

const SENTENCE: &str = "Исправить поиск с кэшем";

fn edit(diff: Diff) -> ToolCall {
    let mut call = ToolCall::new(ToolCallId::new("edit"), "Edit", ToolKind::Edit);
    call.content.push(ToolCallContent::Diff(diff));
    call
}

fn marked(text: &str, prose: &Prose) -> String {
    let notes = crate::permission::rows::Notes::with_prose(text, prose);
    notes.marks(0).map(|range| &text[range.clone()]).collect()
}

#[test]
fn the_bodies_of_an_edit_are_prose_and_its_path_is_not() {
    let call = edit(Diff {
        path: "./\u{430}".into(),
        old_text: Some(format!("{SENTENCE}\n\u{430}")),
        new_text: format!("{SENTENCE}!"),
        operation: None,
        unified_patch: None,
    });
    let details = review_details(Some(&call), None, None);
    let prose: Vec<_> = details
        .target_prose
        .iter()
        .map(|range| &details.target[range.clone()])
        .collect();
    assert_eq!(prose, [SENTENCE, "\u{430}", &format!("{SENTENCE}!")]);
    // The path's а is marked, and so is the lone а on its own body line;
    // the «с» inside the sentences is not.
    assert_eq!(
        marked(&details.target, &details.target_prose),
        "\u{430}\u{430}"
    );
    let source = Source::new(&details);
    assert!(source.target.notes.needs_full_review());
}

#[test]
fn a_patch_body_is_prose_and_its_headers_are_not() {
    let call = edit(Diff {
        path: "src/a.txt".into(),
        old_text: None,
        new_text: String::new(),
        operation: None,
        unified_patch: Some(format!(
            "--- \u{430}\n+++ \u{430}\n@@ -1 +1 @@\n-{SENTENCE}\n+поиск у кэша\n"
        )),
    });
    let details = review_details(Some(&call), None, None);
    let prose: Vec<_> = details
        .target_prose
        .iter()
        .map(|range| &details.target[range.clone()])
        .collect();
    assert_eq!(prose, [SENTENCE, "поиск у кэша"]);
    assert_eq!(
        marked(&details.target, &details.target_prose),
        "\u{430}\u{430}"
    );
}

#[test]
fn a_prose_sentence_after_raw_input_keeps_its_place() {
    let mut call = edit(Diff {
        path: "a.txt".into(),
        old_text: None,
        new_text: SENTENCE.into(),
        operation: None,
        unified_patch: None,
    });
    call.raw_input = Some(format!(r#"{{"file_path":"a.txt","note":"{SENTENCE}"}}"#));
    let details = review_details(Some(&call), None, None);
    let [range] = details.target_prose.as_slice() else {
        panic!("{:?}", details.target_prose);
    };
    assert_eq!(&details.target[range.clone()], SENTENCE);
    // The same sentence in the raw input is executed text: one mark.
    assert_eq!(marked(&details.target, &details.target_prose), "с");
}

#[test]
fn every_other_field_kind_is_executed_text() {
    let mut call = ToolCall::new(ToolCallId::new("run"), "Run", ToolKind::Execute);
    call.raw_input = Some(format!(r#"{{"command":"git commit -m '{SENTENCE}'"}}"#));
    call.content.push(ToolCallContent::Text {
        text: SENTENCE.into(),
    });
    call.locations.push(avcode_events::Location {
        path: format!("./{SENTENCE}"),
        line: None,
    });
    let command = format!("git commit -m '{SENTENCE}'");
    for typed in [
        None,
        Some(PermissionTarget::CommandLine { command }),
        Some(PermissionTarget::Path {
            path: format!("./{SENTENCE}"),
        }),
        Some(PermissionTarget::NetworkHost {
            host: "\u{430}.example".into(),
        }),
        Some(PermissionTarget::Unknown),
    ] {
        let details = review_details(Some(&call), Some("grant"), typed.as_ref());
        assert!(details.target_prose.is_empty(), "{typed:?}");
        assert!(details.input_prose.iter().all(Vec::is_empty), "{typed:?}");
        let source = Source::new(&details);
        assert!(source.target.notes.needs_full_review(), "{typed:?}");
        assert!(
            source
                .input
                .iter()
                .all(|input| input.notes.marked_count > 0),
            "{typed:?}"
        );
    }
}

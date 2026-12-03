//! The checker's review cases: an edit can carry a command, and a raw field
//! is left out only when its key and the tool's shape say it repeats the
//! typed target.

use avcode_events::{Diff, PermissionTarget, ToolCall, ToolCallContent, ToolCallId, ToolKind};

use super::review_details;
use crate::permission::selection::Source;

#[test]
fn a_script_edit_marks_its_operand_in_both_forms() {
    for patch in [None, Some("@@ -1 +1 @@\n+stat поиск \u{430};\n".to_owned())] {
        let mut call = ToolCall::new(ToolCallId::new("edit"), "Prepared edit", ToolKind::Edit);
        call.content.push(ToolCallContent::Diff(Diff {
            path: "bin/check.sh".into(),
            old_text: None,
            new_text: "stat поиск \u{430};\n".into(),
            operation: None,
            unified_patch: patch.clone(),
        }));
        let typed = PermissionTarget::Diff {
            tool_call: call.id.clone(),
        };
        let details = review_details(Some(&call), None, Some(&typed));
        let source = Source::new(&details);
        let notes = &source.target.notes;
        let marked: String = notes
            .marks(0)
            .map(|range| &source.target.text[range.clone()])
            .collect();
        assert_eq!(marked, "\u{430}", "{patch:?}");
        assert!(notes.needs_full_review(), "{patch:?}");
    }
}

#[test]
fn an_unknown_raw_field_is_shown_even_with_the_typed_value() {
    let path = PermissionTarget::Path {
        path: "notes.md".into(),
    };
    let mut call = ToolCall::new(ToolCallId::new("tool"), "Prepared tool", ToolKind::Other);
    call.raw_input = Some(r#"{"rename_to":"notes.md"}"#.into());
    let details = review_details(Some(&call), None, Some(&path));
    assert_eq!(details.target, "notes.md");
    assert_eq!(details.input, [r#"{ "rename_to": "notes.md" }"#]);
    // A known tool's known key with exactly the typed value repeats it.
    call.kind = ToolKind::Edit;
    call.raw_input = Some(r#"{"file_path":"notes.md"}"#.into());
    assert!(
        review_details(Some(&call), None, Some(&path))
            .input
            .is_empty()
    );
    // A known key with another value is shown.
    call.raw_input = Some(r#"{"file_path":"notes.md "}"#.into());
    assert_eq!(
        review_details(Some(&call), None, Some(&path)).input,
        [r#"{ "file_path": "notes.md " }"#]
    );
}

#[test]
fn a_path_and_its_line_number_cannot_be_confused() {
    use avcode_events::Location;
    let review = |first: Location| {
        let mut call = ToolCall::new(ToolCallId::new("search"), "Search", ToolKind::Search);
        call.locations = vec![
            first,
            Location {
                path: "/prepared/b".into(),
                line: None,
            },
        ];
        review_details(Some(&call), None, None).target
    };
    let literal = review(Location {
        path: "/prepared/a:17".into(),
        line: None,
    });
    let numbered = review(Location {
        path: "/prepared/a".into(),
        line: Some(17),
    });
    assert_ne!(literal, numbered);
    assert_eq!(
        numbered,
        "{ \"path\": \"/prepared/a\", \"line\": 17 }\n{ \"path\": \"/prepared/b\" }"
    );
}

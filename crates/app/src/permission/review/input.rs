//! Keep every raw field, including repeated keys, when presenting a permission request.

use avcode_events::ToolKind;
use serde_json::{Deserializer, Value};

/// Which typed field the review already shows as its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Command,
    Path,
    Host,
    Edit,
}

/// The raw keys that carry the typed field in a tool of a known shape. Only
/// such a key, holding exactly the typed text as the only field, repeats
/// the target; an unknown tool or key, or a different value, is shown.
fn known_key(kind: ToolKind, shown: Shown, key: &str) -> bool {
    match (kind, shown) {
        (ToolKind::Execute, Shown::Command) => matches!(key, r#""command""# | r#""cmd""#),
        (ToolKind::Read | ToolKind::Edit | ToolKind::Delete | ToolKind::Move, Shown::Path) => {
            matches!(key, r#""file_path""# | r#""path""# | r#""notebook_path""#)
        }
        _ => false,
    }
}

/// One independently shortenable part per field keeps other fields' names
/// visible. Nothing is left out unless it is exactly the typed target.
pub(super) fn additional(kind: ToolKind, raw: &str, typed: &str, shown: Shown) -> Vec<String> {
    if raw == typed {
        return Vec::new();
    }
    let Some(mut fields) = fields(raw) else {
        return vec![raw.to_owned()];
    };
    let matches = |field: &Field<'_>| field.value.as_str() == Some(typed);
    if matches!(fields.as_slice(), [field] if matches(field) && known_key(kind, shown, field.key)) {
        return Vec::new();
    }
    fields.sort_by_key(|field| (matches(field), field.source.len()));
    object_lines(&fields, raw)
}

pub(super) fn display(kind: ToolKind, raw: &str) -> String {
    let fields = fields(raw);
    if kind == ToolKind::Execute {
        if let Ok(command) = serde_json::from_str::<String>(raw) {
            return command;
        }
        if let Some([field]) = fields.as_deref()
            && matches!(field.key, r#""command""# | r#""cmd""#)
        {
            if let Some(command) = field.value.as_str() {
                return command.to_owned();
            }
            if field
                .value
                .as_array()
                .is_some_and(|args| args.iter().all(Value::is_string))
            {
                return field.source.to_owned();
            }
        }
    }
    fields.map_or_else(
        || raw.to_owned(),
        |fields| object_lines(&fields, raw).join("\n"),
    )
}

struct Field<'a> {
    key: &'a str,
    source: &'a str,
    value: Value,
}

/// Read one field at a time to retain the original value text as well as its
/// parsed value. Parsing the whole object into a map would discard repeated keys.
fn fields(raw: &str) -> Option<Vec<Field<'_>>> {
    let mut rest = raw.trim().strip_prefix('{')?.strip_suffix('}')?.trim();
    let mut fields = Vec::new();
    while !rest.is_empty() {
        let mut key = Deserializer::from_str(rest).into_iter::<String>();
        key.next()?.ok()?;
        let (key, after_key) = rest.split_at(key.byte_offset());
        let after_colon = after_key.trim_start().strip_prefix(':')?.trim_start();
        let mut value = Deserializer::from_str(after_colon).into_iter::<Value>();
        let parsed = value.next()?.ok()?;
        let (source, after_value) = after_colon.split_at(value.byte_offset());
        fields.push(Field {
            key,
            source,
            value: parsed,
        });
        rest = after_value.trim_start();
        if !rest.is_empty() {
            rest = rest.strip_prefix(',')?.trim_start();
            if rest.is_empty() {
                return None;
            }
        }
    }
    Some(fields)
}

fn object_lines(fields: &[Field<'_>], raw: &str) -> Vec<String> {
    if fields.is_empty() {
        return vec![raw.to_owned()];
    }
    fields
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let start = if index == 0 { "{ " } else { "  " };
            let end = if index + 1 == fields.len() { " }" } else { "," };
            format!("{start}{}: {}{end}", field.key, field.source)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use avcode_events::ToolKind::{Edit, Execute, Other, Read};

    use super::{Shown, additional};

    #[test]
    fn only_a_known_field_with_the_typed_value_is_left_out() {
        for (kind, shown, typed, raw, expected) in [
            // Exactly the typed text, nothing else.
            (Execute, Shown::Command, "make", "make", &[][..]),
            // Different bytes are shown, even if only whitespace differs.
            (Execute, Shown::Command, "make", " make\n ", &[" make"]),
            (
                Execute,
                Shown::Command,
                "make",
                r#"{"command":"make"}"#,
                &[],
            ),
            (Edit, Shown::Path, "src/a", r#"{"file_path":"src/a"}"#, &[]),
            (Read, Shown::Path, "src/a", r#"{"path":"src/a"}"#, &[]),
            // The checker's case: an unknown tool's unknown key.
            (
                Other,
                Shown::Path,
                "notes.md",
                r#"{"rename_to":"notes.md"}"#,
                &["\"rename_to\": \"notes.md\""],
            ),
            // An unknown key in a known tool.
            (
                Execute,
                Shown::Command,
                "make",
                r#"{"script":"make"}"#,
                &["\"script\": \"make\""],
            ),
            // A known key under the wrong typed field.
            (
                Read,
                Shown::Command,
                "src/a",
                r#"{"path":"src/a"}"#,
                &["\"path\": \"src/a\""],
            ),
            (
                Execute,
                Shown::Command,
                "make",
                r#"{"command":" make "}"#,
                &["\"command\": \" make \""],
            ),
            (
                Execute,
                Shown::Command,
                "make",
                r#"{"command":"test"}"#,
                &["\"command\": \"test\""],
            ),
            (Execute, Shown::Command, "make", "null", &["null"]),
            (
                Execute,
                Shown::Host,
                "example.test",
                r#"{"command":"printf report"}"#,
                &["\"command\": \"printf report\""],
            ),
            (
                Execute,
                Shown::Command,
                "make",
                r#"{"command":"make","dangerouslyDisableSandbox":true,"timeout":100,"run_in_background":true}"#,
                &[
                    "\"timeout\": 100",
                    "\"dangerouslyDisableSandbox\": true",
                    "\"run_in_background\": true",
                    "\"command\": \"make\"",
                ],
            ),
            (
                Edit,
                Shown::Path,
                "src/a",
                r#"{"file_path":"src/a","content":"new body"}"#,
                &["\"content\": \"new body\"", "\"file_path\": \"src/a\""],
            ),
            (
                Edit,
                Shown::Path,
                "src/a",
                r#"{"location":"src/a","arguments":{"enabled":true}}"#,
                &[
                    "\"arguments\": {\"enabled\":true}",
                    "\"location\": \"src/a\"",
                ],
            ),
            (
                Execute,
                Shown::Command,
                "make",
                r#"{"command":"test","command":"make"}"#,
                &["\"command\": \"test\"", "\"command\": \"make\""],
            ),
        ] {
            let parts = additional(kind, raw, typed, shown);
            assert_eq!(parts.len(), expected.len(), "{raw}");
            for (part, fragment) in parts.iter().zip(expected) {
                assert!(part.contains(fragment), "{part}");
            }
        }
    }
}

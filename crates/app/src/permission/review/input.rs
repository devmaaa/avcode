//! Keep every raw field, including repeated keys, when presenting a permission request.

use avcode_events::ToolKind;
use serde_json::{Deserializer, Value};

/// One independently shortenable part per field keeps other fields' names visible.
pub(super) fn additional(raw: &str, typed: &str) -> Vec<String> {
    if raw.trim() == typed.trim() {
        return Vec::new();
    }
    let Some(mut fields) = fields(raw) else {
        return vec![raw.to_owned()];
    };
    let matches = |field: &Field<'_>| field.value.as_str() == Some(typed);
    if matches!(fields.as_slice(), [field] if matches(field)) {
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
    use super::additional;

    #[test]
    fn only_a_redundant_input_is_left_out() {
        for (typed, raw, expected) in [
            ("make", " make\n ", &[][..]),
            ("make", r#"{"command":"make"}"#, &[]),
            ("src/a", r#"{"file_path":"src/a"}"#, &[]),
            (
                "make",
                r#"{"command":" make "}"#,
                &["\"command\": \" make \""],
            ),
            ("make", r#"{"command":"test"}"#, &["\"command\": \"test\""]),
            ("make", "null", &["null"]),
            (
                "example.test",
                r#"{"command":"printf report"}"#,
                &["\"command\": \"printf report\""],
            ),
            (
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
                "src/a",
                r#"{"file_path":"src/a","content":"new body"}"#,
                &["\"content\": \"new body\"", "\"file_path\": \"src/a\""],
            ),
            (
                "src/a",
                r#"{"location":"src/a","arguments":{"enabled":true}}"#,
                &[
                    "\"arguments\": {\"enabled\":true}",
                    "\"location\": \"src/a\"",
                ],
            ),
            (
                "make",
                r#"{"command":"test","command":"make"}"#,
                &["\"command\": \"test\"", "\"command\": \"make\""],
            ),
        ] {
            let parts = additional(raw, typed);
            assert_eq!(parts.len(), expected.len(), "{raw}");
            for (part, fragment) in parts.iter().zip(expected) {
                assert!(part.contains(fragment), "{part}");
            }
        }
    }
}

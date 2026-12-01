//! Named captures let a plan check dynamic stdio request IDs without knowing
//! the protocol being replayed. Text templates reuse previously captured values.

use std::collections::HashMap;
use std::io;

use serde_json::Value;

#[derive(Default)]
pub(crate) struct Captures(HashMap<String, String>);

impl Captures {
    pub(crate) fn insert(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }

    pub(crate) fn matches(&mut self, expected: &Value, actual: &Value) -> bool {
        self.matches_value(expected, actual, true)
    }

    pub(crate) fn matches_subset(&mut self, expected: &Value, actual: &Value) -> bool {
        self.matches_value(expected, actual, false)
    }

    fn matches_value(&mut self, expected: &Value, actual: &Value, exact: bool) -> bool {
        match (expected, actual) {
            (Value::String(expected), Value::String(actual)) => self.match_text(expected, actual),
            (Value::Array(expected), Value::Array(actual)) => {
                expected.len() == actual.len()
                    && expected
                        .iter()
                        .zip(actual)
                        .all(|(a, b)| self.matches_value(a, b, exact))
            }
            (Value::Object(expected), Value::Object(actual)) => {
                (!exact || expected.len() == actual.len())
                    && expected.iter().all(|(key, value)| {
                        actual
                            .get(key)
                            .is_some_and(|actual| self.matches_value(value, actual, exact))
                    })
            }
            _ => expected == actual,
        }
    }

    pub(crate) fn match_text(&mut self, expected: &str, actual: &str) -> bool {
        let Some((prefix, key, suffix)) = template(expected) else {
            return expected == actual;
        };
        let Some(value) = actual
            .strip_prefix(prefix)
            .and_then(|tail| tail.strip_suffix(suffix))
        else {
            return false;
        };
        if value.is_empty() {
            return false;
        }
        if let Some(saved) = self.0.get(key) {
            return value == saved;
        }
        self.insert(key, value.to_owned());
        true
    }

    pub(crate) fn expand(&self, mut text: &str) -> io::Result<String> {
        let mut output = String::new();
        while let Some((prefix, key, suffix)) = template(text) {
            output.push_str(prefix);
            let value = self
                .0
                .get(key)
                .ok_or_else(|| io::Error::other(format!("missing capture {key}")))?;
            output.push_str(value);
            text = suffix;
        }
        output.push_str(text);
        Ok(output)
    }
}

fn template(text: &str) -> Option<(&str, &str, &str)> {
    let (prefix, tail) = text.split_once("{{")?;
    let (key, suffix) = tail.split_once("}}")?;
    Some((prefix, key, suffix))
}

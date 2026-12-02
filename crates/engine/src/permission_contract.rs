//! Common wire evidence used by each harness's permission contract.

use avcode_events::{PermissionDescription, PermissionTarget};
use serde::de::{self, Deserialize, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::driver::PermissionDetails;

const CONFLICT: &str = "\0avcode:conflicting-field";

impl PermissionDetails {
    pub(crate) fn prepared(mut self) -> Self {
        self.target = Some(PermissionTarget::Review {
            description: PermissionDescription::Prepared,
            scope: None,
            target: self.target.map(Box::new),
        });
        self
    }

    pub(crate) fn describe(mut self, tool: &str, result: Result<(), &'static str>) -> Self {
        let description = match result {
            Ok(()) => PermissionDescription::Described { tool: tool.into() },
            Err(reason) => PermissionDescription::Undescribed {
                tool: tool.into(),
                reason: reason.into(),
            },
        };
        self.target = Some(PermissionTarget::Review {
            description,
            scope: None,
            target: self.target.map(Box::new),
        });
        self
    }
}

pub(crate) fn keys(value: &Value, allowed: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|fields| fields.keys().all(|key| allowed.contains(&key.as_str())))
}

pub(crate) fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

pub(crate) fn path(value: &Value) -> bool {
    text(value) && value.as_str().is_some_and(|text| !text.contains('\0'))
}

pub(crate) fn optional(value: &Value, check: fn(&Value) -> bool) -> bool {
    value.is_null() || check(value)
}

pub(crate) fn conflict(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.contains_key(CONFLICT) || fields.values().any(conflict),
        Value::Array(items) => items.iter().any(conflict),
        _ => false,
    }
}

/// A duplicate with different values makes the containing object ambiguous.
/// Preserve its first value for display, and mark the ambiguity before the
/// ordinary map representation can erase it.
pub(crate) fn decode(line: &[u8]) -> serde_json::Result<Value> {
    let mut deserializer = serde_json::Deserializer::from_slice(line);
    let Wire(value) = Wire::deserialize(&mut deserializer)?;
    deserializer.end()?;
    if value.get(CONFLICT).is_some() {
        return Err(de::Error::custom("ambiguous protocol envelope"));
    }
    Ok(value)
}

struct Wire(Value);

impl<'de> Deserialize<'de> for Wire {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(WireVisitor).map(Self)
    }
}

struct WireVisitor;

impl<'de> Visitor<'de> for WireVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Wire(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut fields = serde_json::Map::new();
        let mut ambiguous = false;
        while let Some((key, Wire(value))) = map.next_entry::<String, Wire>()? {
            if let Some(earlier) = fields.get(&key) {
                ambiguous |= earlier != &value;
            } else {
                fields.insert(key, value);
            }
        }
        if ambiguous {
            fields.insert(CONFLICT.into(), Value::Null);
        }
        Ok(Value::Object(fields))
    }
}

#[cfg(test)]
#[test]
fn wire_conflicts_survive_nested_decode() {
    let clean = decode(br#"{"request":{"command":"one","command":"one"}}"#).unwrap();
    assert!(!conflict(&clean));
    let conflicting = decode(br#"{"request":{"command":"one","command":"two"}}"#).unwrap();
    assert!(conflict(&conflicting["request"]));
    assert!(decode(br#"{"id":1,"id":2}"#).is_err());
}

/// A bounded diagnostic showing field names and their JSON types.
pub(crate) fn shape(value: &Value) -> String {
    fn append(value: &Value, level: usize, budget: &mut usize, out: &mut String) {
        use std::fmt::Write as _;
        let kind = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        out.push_str(kind);
        if level == 0 {
            return;
        }
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    if *budget == 0 {
                        break;
                    }
                    *budget -= 1;
                    let key: String = key.chars().take(64).collect();
                    let _ = write!(out, " {key:?}=");
                    append(value, level - 1, budget, out);
                }
            }
            Value::Array(items) => {
                for item in items {
                    if *budget == 0 {
                        break;
                    }
                    *budget -= 1;
                    out.push_str(" []=");
                    append(item, level - 1, budget, out);
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    append(value, 4, &mut 24, &mut out);
    out
}

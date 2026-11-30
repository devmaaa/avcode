//! The flat form fields avcode can show and turn back into typed content.

use std::collections::BTreeMap;

use avcode_events::{Question, QuestionOption, QuestionResponse};
use serde_json::{Map, Value, json};

use crate::question_notice::{QuestionProblem, looks_secret};

#[derive(Clone, Debug)]
pub(crate) struct QuestionForm(BTreeMap<String, Field>);

#[derive(Clone, Debug)]
enum Field {
    Choice,
    Boolean,
    Text { min: usize, max: usize },
    Number { integer: bool, min: f64, max: f64 },
}

impl QuestionForm {
    pub(crate) fn parse(
        schema: &Value,
        message: Option<&str>,
    ) -> Result<(Vec<Question>, Self), QuestionProblem> {
        if Self::is_sensitive(schema, message) {
            return Err(QuestionProblem::Secret);
        }
        parse(schema).ok_or(QuestionProblem::Form)
    }

    pub(crate) fn is_sensitive(schema: &Value, message: Option<&str>) -> bool {
        message.is_some_and(looks_secret) || sensitive_schema(schema)
    }

    pub(crate) fn content(&self, answers: &[QuestionResponse]) -> Option<Value> {
        let mut content = Map::new();
        for answer in answers {
            content.insert(answer.key.clone(), self.0.get(&answer.key)?.value(answer)?);
        }
        Some(Value::Object(content))
    }
}

fn sensitive_schema(schema: &Value) -> bool {
    sensitive_field(schema)
        || schema["properties"].as_object().is_some_and(|fields| {
            fields
                .iter()
                .any(|(key, field)| looks_secret(key) || sensitive_schema(field))
        })
        || schema.get("items").is_some_and(sensitive_schema)
        || schema["oneOf"]
            .as_array()
            .is_some_and(|options| options.iter().any(sensitive_schema))
}

fn sensitive_field(field: &Value) -> bool {
    ["isSecret", "secret", "x-secret", "writeOnly"]
        .iter()
        .any(|key| field[key] == true || field["_meta"][key] == true)
        || ["title", "description", "format"]
            .iter()
            .any(|key| field[key].as_str().is_some_and(looks_secret))
}

fn parse(schema: &Value) -> Option<(Vec<Question>, QuestionForm)> {
    let properties = schema["properties"].as_object()?;
    if (!schema["type"].is_null() && schema["type"] != "object")
        || properties.is_empty()
        || properties.len() > 32
        || !known_fields(
            schema,
            &[
                "type",
                "properties",
                "required",
                "additionalProperties",
                "title",
                "description",
                "$schema",
                "_meta",
            ],
        )
        || schema
            .get("additionalProperties")
            .is_some_and(|value| !value.is_boolean())
    {
        return None;
    }
    let required = match schema.get("required").filter(|value| !value.is_null()) {
        Some(keys) => keys.as_array()?.as_slice(),
        None => &[],
    };
    if !required
        .iter()
        .all(|key| key.as_str().is_some_and(|key| properties.contains_key(key)))
    {
        return None;
    }
    let mut questions = Vec::new();
    let mut fields = BTreeMap::new();
    for (key, value) in properties {
        if key.is_empty() || key.len() > 256 {
            return None;
        }
        let (field, options) = field(value)?;
        let header = bounded_text(&value["title"], 256);
        let text = bounded_text(&value["description"], 4096)
            .or_else(|| header.clone())
            .unwrap_or_else(|| key.clone());
        questions.push(Question {
            key: key.clone(),
            header,
            text,
            free_text: options.is_empty(),
            options,
            required: required.iter().any(|entry| entry == key),
            multi_select: false,
        });
        fields.insert(key.clone(), field);
    }
    Some((questions, QuestionForm(fields)))
}

fn field(value: &Value) -> Option<(Field, Vec<QuestionOption>)> {
    if value.get("format").is_some_and(|format| !format.is_null()) {
        return None;
    }
    match value["type"].as_str()? {
        "string" => string_field(value),
        "boolean"
            if known_fields(
                value,
                &["type", "title", "description", "default", "format"],
            ) =>
        {
            let options = ["True", "False"]
                .into_iter()
                .map(|label| QuestionOption {
                    label: label.into(),
                    description: None,
                })
                .collect();
            Some((Field::Boolean, options))
        }
        kind @ ("integer" | "number")
            if known_fields(
                value,
                &[
                    "type",
                    "title",
                    "description",
                    "default",
                    "minimum",
                    "maximum",
                    "format",
                ],
            ) =>
        {
            let min = bound(value, "minimum", f64::NEG_INFINITY, Value::as_f64)?;
            let max = bound(value, "maximum", f64::INFINITY, Value::as_f64)?;
            (min <= max).then_some((
                Field::Number {
                    integer: kind == "integer",
                    min,
                    max,
                },
                Vec::new(),
            ))
        }
        _ => None,
    }
}

fn string_field(value: &Value) -> Option<(Field, Vec<QuestionOption>)> {
    if !known_fields(
        value,
        &[
            "type",
            "title",
            "description",
            "default",
            "format",
            "minLength",
            "maxLength",
            "enum",
            "oneOf",
            "enumNames",
        ],
    ) {
        return None;
    }
    let min = bound(value, "minLength", 0, Value::as_u64)?;
    let max = bound(value, "maxLength", 16 * 1024, Value::as_u64)?;
    let min = usize::try_from(min).ok()?;
    let max = usize::try_from(max).ok()?;
    if min > max {
        return None;
    }
    if let Some(options) = value.get("oneOf").or_else(|| value.get("enum")) {
        if value.get("oneOf").is_some() && value.get("enum").is_some() {
            return None;
        }
        return Some((
            Field::Choice,
            choices(options.as_array()?, value.get("enumNames"), min, max)?,
        ));
    }
    Some((Field::Text { min, max }, Vec::new()))
}

fn choices(
    values: &[Value],
    names: Option<&Value>,
    min: usize,
    max: usize,
) -> Option<Vec<QuestionOption>> {
    if values.is_empty() || values.len() > 64 {
        return None;
    }
    let names = match names {
        Some(names) => Some(
            names
                .as_array()
                .filter(|names| names.len() == values.len())?,
        ),
        None => None,
    };
    let mut options = Vec::<QuestionOption>::new();
    for (index, value) in values.iter().enumerate() {
        let (label, description) = if let Some(label) = value.as_str() {
            (
                label,
                names.and_then(|names| bounded_text(&names[index], 1024)),
            )
        } else if known_fields(value, &["const", "title", "description", "_meta"]) {
            (
                value["const"].as_str()?,
                bounded_text(&value["description"], 1024)
                    .or_else(|| bounded_text(&value["title"], 1024)),
            )
        } else {
            return None;
        };
        if label.len() > 512
            || !(min..=max).contains(&label.chars().count())
            || options.iter().any(|option| option.label == label)
        {
            return None;
        }
        options.push(QuestionOption {
            label: label.into(),
            description,
        });
    }
    Some(options)
}

impl Field {
    fn value(&self, answer: &QuestionResponse) -> Option<Value> {
        match self {
            Self::Choice => answer.selected.first().map(|selected| json!(selected)),
            Self::Boolean => match answer.selected.first()?.as_str() {
                "True" => Some(Value::Bool(true)),
                "False" => Some(Value::Bool(false)),
                _ => None,
            },
            Self::Text { min, max } => {
                let text = answer.text.as_ref()?;
                (*min..=*max)
                    .contains(&text.chars().count())
                    .then(|| json!(text))
            }
            Self::Number { integer, min, max } => {
                let parsed: Value = serde_json::from_str(answer.text.as_ref()?).ok()?;
                let number = parsed.as_f64()?;
                ((!integer || parsed.is_i64() || parsed.is_u64())
                    && (*min..=*max).contains(&number))
                .then_some(parsed)
            }
        }
    }
}

fn bound<T>(
    value: &Value,
    key: &str,
    default: T,
    parse: impl FnOnce(&Value) -> Option<T>,
) -> Option<T> {
    value
        .get(key)
        .filter(|value| !value.is_null())
        .map_or(Some(default), parse)
}

fn known_fields(value: &Value, allowed: &[&str]) -> bool {
    value.as_object().is_some_and(|fields| {
        fields
            .keys()
            .all(|key| key == "_meta" || allowed.contains(&key.as_str()))
    })
}

pub(crate) fn bounded_text(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.chars().take(max).collect())
}

#[cfg(test)]
mod tests;

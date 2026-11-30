//! Reconciles streamed text with the snapshots Codex sends on completion.

use std::collections::{BTreeMap, HashMap};

use avcode_events::ThreadEvent;
use serde_json::Value;

use super::{Translation, identity};

#[derive(Default)]
pub(super) struct Text {
    answers: HashMap<String, Stream>,
    last_answer: Option<String>,
    reasoning: HashMap<String, Reasoning>,
    reasoning_order: Vec<String>,
    has_thought: bool,
}

#[derive(Default)]
struct Stream {
    emitted: String,
    finished: bool,
}

#[derive(Default)]
struct Reasoning {
    first_summary: Stream,
    summary: BTreeMap<u64, String>,
    raw: BTreeMap<u64, String>,
    finished: bool,
}

#[derive(Clone, Copy)]
pub(super) enum TextKind {
    Answer,
    Summary,
    Reasoning,
}

impl Text {
    pub(super) fn delta(&mut self, params: &Value, kind: TextKind) -> Translation {
        let (Some(id), Some(text)) = (identity(params, "itemId"), params["delta"].as_str()) else {
            return Translation::notice("ignored an incomplete text delta");
        };
        if text.is_empty() {
            return Translation::default();
        }
        match kind {
            TextKind::Answer => self.answer(id, text, false),
            TextKind::Summary => {
                let index = params["summaryIndex"].as_u64().unwrap_or_default();
                let reasoning = self.reasoning(id);
                if reasoning.finished {
                    return Translation::default();
                }
                // A final snapshot can supply or extend a preceding section.
                if index != 0 {
                    reasoning.summary.entry(index).or_default().push_str(text);
                    return Translation::default();
                }
                let part = &mut reasoning.first_summary;
                let starts_part = part.emitted.is_empty();
                part.emitted.push_str(text);
                self.thought(text, starts_part)
            }
            TextKind::Reasoning => {
                let index = params["contentIndex"].as_u64().unwrap_or_default();
                let reasoning = self.reasoning(id);
                if !reasoning.finished {
                    // The final snapshot can still supply summary sections.
                    reasoning.raw.entry(index).or_default().push_str(text);
                }
                Translation::default()
            }
        }
    }

    pub(super) fn answer(&mut self, id: &str, text: &str, finished: bool) -> Translation {
        let stream = self.answers.entry(id.to_owned()).or_default();
        let Some(text) = stream.append(text, finished) else {
            return Translation::notice("ignored a text snapshot that changed the streamed prefix");
        };
        if text.is_empty() {
            return Translation::default();
        }
        let separated = self.last_answer.as_deref().is_some_and(|last| last != id);
        self.last_answer = Some(id.to_owned());
        Translation::with(ThreadEvent::MessageChunk {
            text: separated_text(text, separated),
        })
    }

    pub(super) fn finish_answer(&mut self, id: &str) -> bool {
        let stream = self.answers.entry(id.to_owned()).or_default();
        !std::mem::replace(&mut stream.finished, true)
    }

    pub(super) fn final_reasoning(&mut self, id: &str, item: &Value) -> Translation {
        let reasoning = self.reasoning(id);
        if std::mem::replace(&mut reasoning.finished, true) {
            return Translation::default();
        }
        let first = reasoning.first_summary.emitted.is_empty();
        let mut first_suffix = None;
        for (index, text) in sections(&item["summary"]) {
            if index == 0 {
                first_suffix = reasoning.first_summary.append(text, true);
            } else {
                reconcile_section(&mut reasoning.summary, index, text);
            }
        }
        for (index, text) in sections(&item["content"]) {
            reconcile_section(&mut reasoning.raw, index, text);
        }
        let summary = std::mem::take(&mut reasoning.summary);
        let raw = std::mem::take(&mut reasoning.raw);
        let mut result = Translation::default();
        if let Some(text) = first_suffix.filter(|text| !text.is_empty()) {
            result.append(self.thought(text, first));
        }
        for text in summary
            .values()
            .chain(raw.values())
            .filter(|text| !text.is_empty())
        {
            result.append(self.thought(text, true));
        }
        result
    }

    pub(super) fn finish(&mut self) -> Translation {
        let mut result = Translation::default();
        for id in std::mem::take(&mut self.reasoning_order) {
            result.append(self.final_reasoning(&id, &Value::Null));
        }
        result
    }

    fn reasoning(&mut self, id: &str) -> &mut Reasoning {
        self.reasoning.entry(id.to_owned()).or_insert_with(|| {
            self.reasoning_order.push(id.to_owned());
            Reasoning::default()
        })
    }

    fn thought(&mut self, text: &str, starts_part: bool) -> Translation {
        let separated = std::mem::replace(&mut self.has_thought, true) && starts_part;
        Translation::with(ThreadEvent::ThoughtChunk {
            text: separated_text(text, separated),
        })
    }
}

impl Stream {
    fn append<'a>(&mut self, text: &'a str, finished: bool) -> Option<&'a str> {
        if self.finished {
            return Some("");
        }
        self.finished = finished;
        if finished {
            text.strip_prefix(&self.emitted)
        } else {
            self.emitted.push_str(text);
            Some(text)
        }
    }
}

fn separated_text(text: &str, separated: bool) -> String {
    if separated {
        format!("\n\n{text}")
    } else {
        text.into()
    }
}

fn reconcile_section(parts: &mut BTreeMap<u64, String>, index: u64, text: &str) {
    let part = parts.entry(index).or_default();
    if let Some(suffix) = text.strip_prefix(part.as_str()) {
        part.push_str(suffix);
    }
}

fn sections(value: &Value) -> impl Iterator<Item = (u64, &str)> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, value)| Some((index as u64, value.as_str()?)))
}

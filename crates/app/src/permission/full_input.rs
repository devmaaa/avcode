//! The part of a waiting request's input that its log entry left out for
//! size, read back from the saved original so the review can show all of
//! it. Until it has arrived, the request cannot be allowed.

use avcode_events::{RequestId, Seq, ToolCall, ToolCallContent};

/// Where the call's withheld parts are saved, as the call says now. A
/// later update that withholds other input names other entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Saved {
    raw_input: Option<Seq>,
    content: Option<Seq>,
}

impl Saved {
    /// The saved entries holding what the call withholds, or `None` when
    /// nothing is withheld or a withheld part was never saved (then the
    /// request can only be refused).
    pub(crate) fn of(call: &ToolCall) -> Option<Self> {
        let payload = &call.payload;
        let raw_input = match (payload.raw_input_bytes, payload.raw_input_at) {
            (_, Some(at)) => Some(at),
            (None, None) => None,
            (Some(_), None) => return None,
        };
        let truncated = call
            .content
            .iter()
            .any(|content| matches!(content, ToolCallContent::Truncated { .. }));
        let content = match payload.content_at {
            Some(at) => Some(at),
            None if truncated => return None,
            None => None,
        };
        (raw_input.is_some() || content.is_some()).then_some(Self { raw_input, content })
    }

    /// The entries to read, each once.
    pub(crate) fn entries(self) -> Vec<Seq> {
        let mut entries: Vec<Seq> = self.raw_input.into_iter().chain(self.content).collect();
        entries.dedup();
        entries
    }
}

/// What loading the withheld input of one request has reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    Loading,
    /// Every withheld part arrived. The review is built from them and the
    /// call's other fields as they are at the time, so a later change to
    /// the call (an inline diff, a title) is never hidden behind it.
    Complete,
    /// A part could not be read back; the request can only be refused.
    Unavailable,
}

/// Reading back one request's withheld input.
#[derive(Clone, Debug)]
pub(crate) struct FullInput {
    saved: Saved,
    pending: Vec<(RequestId, Seq)>,
    raw_input: Option<String>,
    content: Option<Vec<ToolCallContent>>,
    progress: Progress,
}

impl FullInput {
    pub(crate) fn new(saved: Saved, requests: Vec<(RequestId, Seq)>) -> Self {
        Self {
            saved,
            pending: requests,
            raw_input: None,
            content: None,
            progress: Progress::Loading,
        }
    }

    /// Whether this reading is for the call as it is now.
    pub(crate) fn reads(&self, saved: Saved) -> bool {
        self.saved == saved
    }

    pub(crate) fn next_read(&self) -> Option<(RequestId, Seq)> {
        self.pending.first().copied()
    }

    pub(crate) fn unavailable(&self) -> bool {
        self.progress == Progress::Unavailable
    }

    pub(crate) fn awaits(&self, request: RequestId) -> bool {
        self.pending.iter().any(|(pending, _)| *pending == request)
    }

    /// Takes one answer. When the last arrives, the reading is complete
    /// when every withheld part came back with something in it.
    pub(crate) fn receive(&mut self, answer: Answer, call: &ToolCall) {
        let Some(at) = self
            .pending
            .iter()
            .position(|(pending, _)| *pending == answer.request)
        else {
            return;
        };
        let (_, seq) = self.pending.remove(at);
        // An empty read-back is as good as none: it cannot be what was left
        // out for size.
        if answer.seq == seq {
            if self.saved.raw_input == Some(seq) {
                self.raw_input = answer
                    .raw_input
                    .filter(|raw| !matches!(raw.trim(), "" | "null"));
            }
            if self.saved.content == Some(seq) {
                self.content = answer.content.filter(|content| !content.is_empty());
            }
        }
        if !self.pending.is_empty() {
            return;
        }
        self.progress = if Saved::of(call) == Some(self.saved)
            && (self.saved.raw_input.is_none() || self.raw_input.is_some())
            && (self.saved.content.is_none() || self.content.is_some())
        {
            Progress::Complete
        } else {
            Progress::Unavailable
        };
    }

    /// The reading stopped before every answer came (the engine's stream
    /// lagged or the command could not be sent).
    pub(crate) fn interrupted(&mut self) {
        if self.progress == Progress::Loading {
            self.pending.clear();
            self.progress = Progress::Unavailable;
        }
    }

    pub(super) fn loading(&self) -> bool {
        self.progress == Progress::Loading
    }

    pub(crate) fn revision(&self) -> (Saved, Progress) {
        (self.saved, self.progress)
    }

    pub(super) fn completed_call(&self, call: &ToolCall) -> Option<ToolCall> {
        (self.progress == Progress::Complete)
            .then(|| self.fill(call))
            .flatten()
    }

    fn fill(&self, call: &ToolCall) -> Option<ToolCall> {
        let mut full = ToolCall {
            id: call.id.clone(),
            title: call.title.clone(),
            kind: call.kind,
            status: call.status,
            progress: call.progress.clone(),
            content: Vec::new(),
            locations: call.locations.clone(),
            raw_input: None,
            raw_output: None,
            payload: call.payload,
        };
        if self.saved.raw_input.is_some() {
            full.raw_input = Some(self.raw_input.clone()?);
            full.payload.raw_input_bytes = None;
            full.payload.raw_input_at = None;
        } else {
            full.raw_input.clone_from(&call.raw_input);
        }
        if self.saved.content.is_some() {
            full.content = with_plan_tail(self.content.as_ref()?, &call.content)?;
            full.payload.content_at = None;
        } else {
            full.content.clone_from(&call.content);
        }
        (!super::input_withheld(&full)).then_some(full)
    }
}

// The saved content replaces the preview marker. Proposed-plan chunks
// appended to that marker arrived later and are still part of the review.
fn with_plan_tail(
    original: &[ToolCallContent],
    preview: &[ToolCallContent],
) -> Option<Vec<ToolCallContent>> {
    let added = match preview {
        [] => &[][..],
        [ToolCallContent::Truncated { .. }, added @ ..] => added,
        _ => return None,
    };
    let mut content = original.to_vec();
    for part in added {
        let ToolCallContent::Text { text } = part else {
            return None;
        };
        match content.last_mut() {
            Some(ToolCallContent::Text { text: previous }) => previous.push_str(text),
            _ => content.push(part.clone()),
        }
    }
    Some(content)
}

/// One answer from the engine for a saved entry.
pub(crate) struct Answer {
    pub(crate) seq: Seq,
    pub(crate) request: RequestId,
    pub(crate) content: Option<Vec<ToolCallContent>>,
    pub(crate) raw_input: Option<String>,
}

#[cfg(test)]
mod tests {
    use avcode_events::{ToolCallId, ToolKind};

    use super::*;

    fn withheld(raw_at: Option<u64>, content_at: Option<u64>) -> ToolCall {
        let mut call = ToolCall::new(ToolCallId::new("edit"), "Edit", ToolKind::Edit);
        call.payload.raw_input_bytes = Some(70_000);
        call.payload.raw_input_at = raw_at.map(Seq);
        if let Some(at) = content_at {
            call.payload.content_at = Some(Seq(at));
            call.content = vec![ToolCallContent::Truncated {
                original_bytes: 90_000,
                omitted_bytes: None,
            }];
        }
        call
    }

    #[test]
    fn read_back_keeps_plan_chunks_after_the_retained_content() {
        let text = |text: &str| ToolCallContent::Text { text: text.into() };
        let mut call = withheld(None, Some(6));
        call.payload.raw_input_bytes = None;
        call.content.push(text(" plus the later plan"));
        let saved = Saved::of(&call).unwrap();
        let mut input = FullInput::new(saved, vec![(RequestId(1), Seq(6))]);
        input.receive(
            Answer {
                request: RequestId(1),
                seq: Seq(6),
                content: Some(vec![text("Initial plan")]),
                raw_input: None,
            },
            &call,
        );
        let complete = input.completed_call(&call).unwrap();
        assert_eq!(
            complete.content,
            vec![text("Initial plan plus the later plan")]
        );
    }

    #[test]
    fn only_saved_parts_can_be_read_back() {
        let complete = ToolCall::new(ToolCallId::new("ls"), "List", ToolKind::Execute);
        assert_eq!(Saved::of(&complete), None);
        assert_eq!(Saved::of(&withheld(None, None)), None);
        assert_eq!(
            Saved::of(&withheld(Some(4), Some(4))).map(Saved::entries),
            Some(vec![Seq(4)])
        );
        assert_eq!(
            Saved::of(&withheld(Some(4), Some(6))).map(Saved::entries),
            Some(vec![Seq(4), Seq(6)])
        );
    }

    #[test]
    fn the_review_is_complete_only_when_every_part_arrived() {
        let call = withheld(Some(4), Some(6));
        let saved = Saved::of(&call).unwrap_or_else(|| unreachable!());
        let mut input = FullInput::new(saved, vec![(RequestId(1), Seq(4)), (RequestId(2), Seq(6))]);
        input.receive(
            Answer {
                request: RequestId(1),
                seq: Seq(4),
                content: None,
                raw_input: Some(r#"{"file_path":"a.rs","new_string":"whole edit"}"#.into()),
            },
            &call,
        );
        assert_eq!(input.progress, Progress::Loading);
        assert!(input.completed_call(&call).is_none());
        input.receive(
            Answer {
                request: RequestId(2),
                seq: Seq(6),
                content: Some(vec![ToolCallContent::Text {
                    text: "the change".into(),
                }]),
                raw_input: None,
            },
            &call,
        );
        assert_eq!(input.progress, Progress::Complete);
        let full = input.completed_call(&call).unwrap();
        assert!(!super::super::input_withheld(&full));
        assert!(full.raw_input.unwrap().contains("whole edit"));

        let mut missing =
            FullInput::new(saved, vec![(RequestId(3), Seq(4)), (RequestId(4), Seq(6))]);
        for request_id in [3, 4] {
            missing.receive(
                Answer {
                    request: RequestId(request_id),
                    seq: if request_id == 3 { Seq(4) } else { Seq(6) },
                    content: None,
                    raw_input: None,
                },
                &call,
            );
        }
        assert_eq!(missing.progress, Progress::Unavailable);
        assert!(missing.completed_call(&call).is_none());
    }

    #[test]
    fn a_read_back_review_follows_a_later_change_to_the_inline_diff() {
        let diff = |text: &str| {
            ToolCallContent::Diff(avcode_events::Diff {
                path: "a.rs".into(),
                old_text: Some("old".into()),
                new_text: text.into(),
                operation: None,
                unified_patch: None,
            })
        };
        let mut call = withheld(Some(4), None);
        call.content = vec![diff("first change")];
        let saved = Saved::of(&call).unwrap_or_else(|| unreachable!());
        let mut input = FullInput::new(saved, vec![(RequestId(1), Seq(4))]);
        input.receive(
            Answer {
                request: RequestId(1),
                seq: Seq(4),
                content: None,
                raw_input: Some(r#"{"file_path":"a.rs"}"#.into()),
            },
            &call,
        );
        let mut changed = call.clone();
        changed.content = vec![diff("second change")];
        let full = input.completed_call(&changed).unwrap();
        assert_eq!(full.content, vec![diff("second change")]);
    }
}

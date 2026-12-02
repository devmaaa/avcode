use avcode_events::{RequestId, Seq, ToolCallContent};

/// The single saved tool result currently open for review in a thread.
#[derive(Default)]
pub(crate) struct ToolReview {
    selected: Option<(Seq, Review)>,
    bytes: usize,
}

enum Review {
    Loading(RequestId),
    Loaded(Option<Vec<ToolCallContent>>),
}

impl ToolReview {
    /// Starts loading `seq`, letting go of the entry open before, which is
    /// returned so its row can shrink back.
    pub(crate) fn begin(&mut self, seq: Seq, request: RequestId) -> Option<Seq> {
        self.bytes = 0;
        self.selected
            .replace((seq, Review::Loading(request)))
            .map(|(previous, _)| previous)
            .filter(|&previous| previous != seq)
    }

    pub(crate) fn complete(
        &mut self,
        request: RequestId,
        seq: Option<Seq>,
        content: Option<Vec<ToolCallContent>>,
    ) -> bool {
        let Some((selected, Review::Loading(pending))) = self.selected else {
            return false;
        };
        if request != pending || seq.is_some_and(|seq| seq != selected) {
            return false;
        }
        self.bytes = content.as_ref().map_or(0, super::replay::encoded_size);
        self.selected = Some((selected, Review::Loaded(content)));
        true
    }

    pub(crate) fn held_bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn retain(&mut self, in_window: impl FnOnce(Seq) -> bool) {
        if self
            .selected
            .as_ref()
            .is_some_and(|(seq, _)| !in_window(*seq))
        {
            self.selected = None;
            self.bytes = 0;
        }
    }

    pub(crate) fn content(&self, seq: Seq) -> Option<&[ToolCallContent]> {
        let (at, Review::Loaded(Some(content))) = self.selected.as_ref()? else {
            return None;
        };
        (*at == seq).then_some(content)
    }

    pub(crate) fn load_label(&self, seq: Seq) -> Option<(&'static str, bool)> {
        match self.selected.as_ref().filter(|(at, _)| *at == seq) {
            Some((_, Review::Loaded(Some(_)))) => None,
            Some((_, Review::Loaded(None))) => Some(("Saved output unavailable. Retry", true)),
            Some((_, Review::Loading(_))) => Some(("Loading saved output…", false)),
            None => Some(("Load saved output", true)),
        }
    }

    pub(crate) fn interrupted(&mut self) {
        if let Some((seq, Review::Loading(_))) = self.selected {
            self.selected = Some((seq, Review::Loaded(None)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_cannot_replace_another_entry_or_request() {
        let mut review = ToolReview::default();
        review.begin(Seq(2), RequestId(1));
        review.begin(Seq(3), RequestId(2));
        assert!(!review.complete(RequestId(1), Some(Seq(2)), None));
        assert!(!review.complete(RequestId(2), Some(Seq(2)), None));
        let content = vec![ToolCallContent::Text {
            text: "Full plan".into(),
        }];
        assert!(review.complete(RequestId(2), Some(Seq(3)), Some(content.clone())));
        assert_eq!(review.content(Seq(3)), Some(content.as_slice()));
        assert_eq!(review.content(Seq(2)), None);
    }
}

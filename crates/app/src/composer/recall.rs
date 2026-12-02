//! Recall sent prompts while keeping the text that was in the composer.

use crate::thread::Item;

#[derive(Default)]
pub(crate) struct Recall {
    active: Option<Recalled>,
}

struct Recalled {
    item: Option<usize>,
    text: String,
}

impl Recall {
    pub(crate) fn preview(&self) -> Option<&str> {
        self.active.as_ref().map(|r| r.text.as_str())
    }

    pub(crate) fn showing(&self, text: &str) -> bool {
        self.preview() == Some(text)
    }

    pub(crate) fn dismiss(&mut self) -> bool {
        self.active.take().is_some()
    }

    pub(crate) fn history_changed(&mut self) {
        if let Some(active) = &mut self.active {
            active.item = None;
        }
    }

    pub(crate) fn step(
        &mut self,
        items: &[Item],
        prompts: &[usize],
        draft: &str,
        back: bool,
    ) -> Option<String> {
        let at = self
            .active
            .as_ref()
            .and_then(|r| r.item)
            .and_then(|item| prompts.binary_search(&item).ok());
        let next = if back {
            at.unwrap_or(prompts.len()).checked_sub(1)?
        } else {
            self.active.as_ref()?;
            at.map_or(prompts.len(), |at| at + 1)
        };
        let Some(&item) = prompts.get(next) else {
            self.dismiss();
            return Some(draft.to_owned());
        };
        let Some(Item::User { text }) = items.get(item) else {
            return None;
        };
        if text.len() > super::drafts::MAX_DRAFT_BYTES {
            return None;
        }
        self.active = Some(Recalled {
            item: Some(item),
            text: text.clone(),
        });
        Some(text.clone())
    }

    pub(crate) fn at_edge(&self, text: &str, cursor: usize, back: bool) -> bool {
        let recalling = self.showing(text);
        (cursor == 0 && (back || recalling)) || (cursor == text.len() && (!back || recalling))
    }
}

/// Restore the prior prompt while retaining a draft that is already in progress.
pub(crate) fn restore(previous: &str, draft: &str) -> String {
    if draft.is_empty() {
        return previous.to_owned();
    }
    if draft == previous
        || draft
            .strip_prefix(previous)
            .is_some_and(|tail| tail.starts_with("\n\n"))
    {
        return draft.to_owned();
    }
    format!("{previous}\n\n{draft}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recalls_both_ways_and_restores_the_unsent_draft() {
        let items = ["first", "second"].map(|text| Item::User { text: text.into() });
        let mut recall = Recall::default();
        assert!(!recall.at_edge("draft", 2, true));
        assert!(recall.at_edge("draft", 0, true));
        assert_eq!(
            recall.step(&items, &[0, 1], "draft", true).as_deref(),
            Some("second")
        );
        assert!(recall.at_edge("second", 6, true));
        assert_eq!(
            recall.step(&items, &[0, 1], "draft", true).as_deref(),
            Some("first")
        );
        assert_eq!(
            recall.step(&items, &[0, 1], "draft", false).as_deref(),
            Some("second")
        );
        assert_eq!(
            recall.step(&items, &[0, 1], "draft", false).as_deref(),
            Some("draft")
        );
    }

    #[test]
    fn editing_a_recalled_prompt_starts_a_new_recall_from_that_draft() {
        let items = [Item::User {
            text: "sent".into(),
        }];
        let mut recall = Recall::default();
        recall.step(&items, &[0], "draft", true);
        assert!(recall.dismiss());
        assert_eq!(recall.step(&items, &[0], "edited", false), None);
        recall.step(&items, &[0], "edited", true);
        assert_eq!(
            recall.step(&items, &[0], "edited", false).as_deref(),
            Some("edited")
        );
    }
    #[test]
    fn restoring_an_ended_turn_keeps_an_unsent_draft_once() {
        assert_eq!(restore("Retry this", ""), "Retry this");
        let draft = restore("Retry this", "New details");
        assert_eq!(draft, "Retry this\n\nNew details");
        assert_eq!(restore("Retry this", &draft), draft);
    }
}

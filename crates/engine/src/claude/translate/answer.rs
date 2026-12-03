//! The visible answer used to recognize a literal suffix in Claude's result.

use avcode_events::ThreadEvent;

#[derive(Debug, Default)]
pub(super) struct Answer {
    fragments: Vec<Fragment>,
}

#[derive(Debug)]
struct Fragment {
    id: String,
    text: String,
}

impl Answer {
    pub(super) fn observe(&mut self, event: &ThreadEvent) {
        match event {
            ThreadEvent::MessageItem { id } => self.fragments.push(Fragment {
                id: id.clone(),
                text: String::new(),
            }),
            ThreadEvent::MessageChunk { text } => {
                if let Some(current) = self.fragments.last_mut() {
                    current.text.push_str(text);
                }
            }
            ThreadEvent::MessageCorrected { id, text, .. } => {
                let mut matching = self.fragments.iter_mut().filter(|item| &item.id == id);
                if let Some(first) = matching.next() {
                    first.text.clone_from(text);
                }
                for item in matching {
                    item.text.clear();
                }
            }
            _ => {}
        }
    }

    pub(super) fn retract(&mut self, ids: &[String]) {
        self.fragments.retain(|item| !ids.contains(&item.id));
    }

    pub(super) fn text(&self) -> String {
        self.fragments
            .iter()
            .map(|item| item.text.as_str())
            .collect()
    }

    pub(super) fn suffix<'a>(&self, result: &'a str) -> Option<&'a str> {
        let rest = self
            .fragments
            .iter()
            .try_fold(result, |rest, item| rest.strip_prefix(&item.text))?;
        (!rest.is_empty() && rest.len() < result.len()).then_some(rest)
    }
}

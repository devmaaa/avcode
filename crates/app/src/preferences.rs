//! Presentation choices, the local defaults for a new thread and the
//! person's pinned models.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use avcode_events::{DriverSpec, Harness, ThreadId};

use crate::composer::dock::models::Pins;

mod format;

pub(crate) const MIN_WIDTH: u16 = 230;
pub(crate) const MAX_WIDTH: u16 = 480;
const RECENT_LIMIT: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Grouping {
    #[default]
    Folder,
    Flat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Activity,
    Created,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Preferences {
    pub(crate) sidebar_width: Option<u16>,
    pub(crate) sidebar_visible: bool,
    pub(crate) collapsed: BTreeSet<Option<String>>,
    pub(crate) collapsed_parents: BTreeSet<ThreadId>,
    pub(crate) grouping: Grouping,
    pub(crate) sort: Sort,
    pub(crate) appearance: Appearance,
    pub(crate) recent_folders: Vec<String>,
    pub(crate) last_driver: BTreeMap<String, DriverSpec>,
    pub(crate) last_thread: Option<ThreadId>,
    /// Models pinned on the harness shelf: a tab's key and a model id.
    pub(crate) pinned_models: Pins,
    pub(crate) harness_pins: [Option<PathBuf>; 3],
}

#[derive(Clone)]
pub(crate) enum Change {
    SidebarWidth(u16),
    ToggleSidebar,
    ToggleFolder(Option<String>),
    ToggleChildren(ThreadId),
    ForgetChildren(ThreadId),
    Grouping(Grouping),
    Sort(Sort),
    Appearance(Appearance),
    Started(String, DriverSpec),
    Selected(Option<ThreadId>),
    /// Pin or unpin a model: a tab's key and the model's id.
    TogglePin(String, String),
    HarnessPin(Harness, Option<PathBuf>),
}

impl Change {
    /// A change that decides what runs, named for the person: it is
    /// pending until written, and a quit waits for it.
    pub(crate) fn critical(&self) -> Option<&'static str> {
        match self {
            Self::HarnessPin(..) => Some(CRITICAL[0]),
            Self::Started(..) => Some(CRITICAL[1]),
            _ => None,
        }
    }
}

/// The names of the changes that decide what runs.
const CRITICAL: [&str; 2] = [
    "the installation chosen for a harness",
    "the harness chosen for a working folder",
];

/// A critical change's name as recorded, if it is one avcode knows.
pub(crate) fn critical_name(recorded: &str) -> Option<&'static str> {
    CRITICAL.into_iter().find(|name| *name == recorded)
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            sidebar_width: None,
            sidebar_visible: true,
            collapsed: BTreeSet::new(),
            collapsed_parents: BTreeSet::new(),
            grouping: Grouping::Folder,
            sort: Sort::Activity,
            appearance: Appearance::System,
            recent_folders: Vec::new(),
            last_driver: BTreeMap::new(),
            last_thread: None,
            pinned_models: Pins::new(),
            harness_pins: Default::default(),
        }
    }
}

impl Preferences {
    pub(crate) fn apply(&mut self, change: Change) -> bool {
        match change {
            Change::SidebarWidth(width) => replace(
                &mut self.sidebar_width,
                Some(width.clamp(MIN_WIDTH, MAX_WIDTH)),
            ),
            Change::ToggleSidebar => {
                self.sidebar_visible = !self.sidebar_visible;
                true
            }
            Change::ToggleFolder(folder) => {
                if !self.collapsed.remove(&folder) {
                    self.collapsed.insert(folder);
                }
                true
            }
            Change::ToggleChildren(parent) => {
                if !self.collapsed_parents.remove(&parent) {
                    self.collapsed_parents.insert(parent);
                }
                true
            }
            Change::ForgetChildren(parent) => self.collapsed_parents.remove(&parent),
            Change::Grouping(value) => replace(&mut self.grouping, value),
            Change::Sort(value) => replace(&mut self.sort, value),
            Change::Appearance(value) => replace(&mut self.appearance, value),
            Change::Selected(value) => replace(&mut self.last_thread, value),
            Change::Started(folder, driver) => self.remember(folder, driver),
            Change::HarnessPin(harness, path) => harness.index().is_some_and(|index| {
                path.as_ref().is_none_or(|path| path.is_absolute())
                    && replace(&mut self.harness_pins[index], path)
            }),
            Change::TogglePin(tab, model) => {
                let pin = (tab, model);
                if !self.pinned_models.remove(&pin) {
                    self.pinned_models.insert(pin);
                }
                true
            }
        }
    }

    fn remember(&mut self, folder: String, driver: DriverSpec) -> bool {
        let changed_driver = self.last_driver.get(&folder) != Some(&driver);
        let changed_order = self.recent_folders.first() != Some(&folder);
        if changed_driver {
            self.last_driver.insert(folder.clone(), driver);
        }
        if changed_order {
            self.recent_folders.retain(|item| item != &folder);
            self.recent_folders.insert(0, folder);
            self.recent_folders.truncate(RECENT_LIMIT);
        }
        changed_order || changed_driver
    }

    pub(crate) fn encode(&self) -> String {
        format::encode(self)
    }

    pub(crate) fn decode(text: &str) -> Option<Self> {
        format::decode(text)
    }
}

fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    if *slot == value {
        false
    } else {
        *slot = value;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_width_visibility_and_folders_are_reversible() {
        let mut prefs = Preferences::default();
        assert!(prefs.apply(Change::ToggleSidebar));
        assert!(!prefs.sidebar_visible);
        assert!(prefs.apply(Change::ToggleSidebar));
        assert!(prefs.sidebar_visible);
        assert!(prefs.apply(Change::SidebarWidth(999)));
        assert_eq!(prefs.sidebar_width, Some(MAX_WIDTH));
        assert!(!prefs.apply(Change::SidebarWidth(MAX_WIDTH)));
        assert!(prefs.apply(Change::ToggleFolder(Some("/projects/demo".into()))));
        assert!(prefs.collapsed.contains(&Some("/projects/demo".into())));
        assert!(prefs.apply(Change::ToggleFolder(Some("/projects/demo".into()))));
        assert!(prefs.collapsed.is_empty());
    }

    #[test]
    fn saving_the_same_presentation_choice_is_idempotent() {
        let mut prefs = Preferences::default();
        assert!(prefs.apply(Change::Grouping(Grouping::Flat)));
        assert!(!prefs.apply(Change::Grouping(Grouping::Flat)));
        assert!(prefs.apply(Change::Sort(Sort::Created)));
        assert!(!prefs.apply(Change::Sort(Sort::Created)));
        assert!(prefs.apply(Change::Appearance(Appearance::Dark)));
        assert!(!prefs.apply(Change::Appearance(Appearance::Dark)));
        let thread = ThreadId::new("saved");
        assert!(prefs.apply(Change::Selected(Some(thread.clone()))));
        assert_eq!(prefs.last_thread, Some(thread));
        assert!(prefs.apply(Change::Selected(None)));
    }

    #[test]
    fn a_pin_toggles() {
        let mut prefs = Preferences::default();
        let pin = Change::TogglePin("codex".into(), "gpt".into());
        assert!(prefs.apply(pin.clone()));
        assert!(
            prefs
                .pinned_models
                .contains(&("codex".into(), "gpt".into()))
        );
        assert!(prefs.apply(pin));
        assert!(prefs.pinned_models.is_empty());
    }

    #[test]
    fn recent_folders_are_bounded_and_harnesses_are_remembered_per_folder() {
        let mut prefs = Preferences::default();
        for index in 0..15 {
            prefs.apply(Change::Started(
                format!("/project/{index}"),
                DriverSpec::Codex,
            ));
        }
        assert_eq!(prefs.recent_folders.len(), RECENT_LIMIT);
        assert_eq!(prefs.last_driver.len(), 15);
        assert_eq!(prefs.last_driver["/project/0"], DriverSpec::Codex);
        assert!(prefs.apply(Change::Started("/project/7".into(), DriverSpec::Claude)));
        assert_eq!(
            prefs.recent_folders.first().map(String::as_str),
            Some("/project/7")
        );
        assert_eq!(prefs.last_driver["/project/7"], DriverSpec::Claude);
        assert!(!prefs.apply(Change::Started("/project/7".into(), DriverSpec::Claude)));
    }
}

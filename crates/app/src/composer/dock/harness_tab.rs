//! The harness shelf's tabs along its top: the person's pinned models, one
//! tab per harness avcode can run, then the prepared demos.

use avcode_events::{CatalogueKey, DriverSpec, Harness};

/// What the harness shelf lists: the pinned models of every harness, or one
/// harness's catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShelfTab {
    Pinned,
    Harness(HarnessTab),
}

impl ShelfTab {
    pub(crate) const ALL: [Self; 5] = [
        Self::Pinned,
        Self::Harness(HarnessTab::Claude),
        Self::Harness(HarnessTab::Codex),
        Self::Harness(HarnessTab::Antigravity),
        Self::Harness(HarnessTab::Demos),
    ];

    /// The tab beside this one, wrapping at the ends.
    pub(crate) fn beside(self, right: bool) -> Self {
        let index = Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0);
        let count = Self::ALL.len();
        Self::ALL[if right {
            (index + 1) % count
        } else {
            (index + count - 1) % count
        }]
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Pinned => "Pinned",
            Self::Harness(tab) => tab.label(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum HarnessTab {
    Claude,
    Codex,
    Antigravity,
    Demos,
}

impl HarnessTab {
    pub(crate) const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Antigravity, Self::Demos];

    /// The tab a driver belongs to.
    pub(crate) fn of(driver: &DriverSpec) -> Self {
        match driver {
            DriverSpec::Claude => Self::Claude,
            DriverSpec::Codex => Self::Codex,
            DriverSpec::Antigravity => Self::Antigravity,
            DriverSpec::Scripted { .. } | DriverSpec::Unknown => Self::Demos,
        }
    }

    /// The harness the tab chooses, when it is one.
    pub(crate) fn driver(self) -> Option<DriverSpec> {
        match self {
            Self::Claude => Some(DriverSpec::Claude),
            Self::Codex => Some(DriverSpec::Codex),
            Self::Antigravity => Some(DriverSpec::Antigravity),
            Self::Demos => None,
        }
    }

    /// How a pin names the tab in the preferences file.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Demos => "demos",
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.key() == key)
    }

    /// The catalogue the tab shows when no thread decides it: what the
    /// harness reported, or the scripted driver's demo.
    pub(crate) fn catalogue(self) -> CatalogueKey {
        match self {
            Self::Claude => CatalogueKey::Harness {
                harness: Harness::ClaudeCode,
            },
            Self::Codex => CatalogueKey::Harness {
                harness: Harness::Codex,
            },
            Self::Antigravity => CatalogueKey::Harness {
                harness: Harness::Antigravity,
            },
            Self::Demos => CatalogueKey::Scripted,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Antigravity => "AGY",
            Self::Demos => "Demos",
        }
    }

    pub(crate) fn provider(self) -> &'static str {
        match self {
            Self::Claude => "Anthropic",
            Self::Codex => "OpenAI",
            Self::Antigravity => "Google",
            Self::Demos => "Prepared scripts",
        }
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{CatalogueKey, DriverSpec};

    use super::{HarnessTab, ShelfTab};

    #[test]
    fn drivers_find_their_tab_and_tabs_wrap() {
        assert_eq!(HarnessTab::of(&DriverSpec::Codex), HarnessTab::Codex);
        assert_eq!(
            HarnessTab::of(&DriverSpec::Scripted { script: "x".into() }),
            HarnessTab::Demos
        );
        let demos = ShelfTab::Harness(HarnessTab::Demos);
        assert_eq!(demos.beside(true), ShelfTab::Pinned);
        assert_eq!(ShelfTab::Pinned.beside(false), demos);
        assert_eq!(
            ShelfTab::Pinned.beside(true),
            ShelfTab::Harness(HarnessTab::Claude)
        );
        assert_eq!(HarnessTab::Demos.driver(), None);
    }

    #[test]
    fn a_tab_keeps_its_key_and_names_its_catalogue() {
        for tab in HarnessTab::ALL {
            assert_eq!(HarnessTab::from_key(tab.key()), Some(tab));
        }
        assert_eq!(HarnessTab::from_key("pinned"), None);
        assert_eq!(HarnessTab::Demos.catalogue(), CatalogueKey::Scripted);
    }
}

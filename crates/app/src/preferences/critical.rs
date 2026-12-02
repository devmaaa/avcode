//! The preference fields that decide what runs: the installation pinned
//! for a harness, and the harness chosen for a working folder. Each is
//! tracked as its own field while it is pending, named for the person, and
//! compared by its own persisted value, never by the whole file.

use avcode_events::{DriverSpec, Harness};

use super::{Change, Preferences};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Critical {
    /// The installation pinned for a harness.
    Pin(Harness),
    /// The harness chosen for a working folder.
    Folder(String),
}

impl Ord for Critical {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for Critical {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Change {
    /// The field this change sets, when it decides what runs: it is
    /// pending until written, and a quit waits for it.
    pub(crate) fn critical(&self) -> Option<Critical> {
        match self {
            Self::HarnessPin(harness, _) => Some(Critical::Pin(*harness)),
            Self::Started(folder, _) => Some(Critical::Folder(folder.clone())),
            _ => None,
        }
    }
}

impl Critical {
    /// A stable key for the field, for the writer and a recovery row.
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Pin(harness) => format!("pin:{}", harness.key()),
            Self::Folder(folder) => format!("folder:{folder}"),
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        if let Some(harness) = key.strip_prefix("pin:") {
            return Harness::from_key(harness).map(Self::Pin);
        }
        key.strip_prefix("folder:")
            .map(|folder| Self::Folder(folder.to_owned()))
    }

    /// The field, named for the person.
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Pin(harness) => {
                let harness = match harness {
                    Harness::ClaudeCode => "Claude Code",
                    Harness::Codex => "Codex",
                    Harness::Antigravity => "Antigravity",
                    Harness::Unknown => "a harness",
                };
                format!("the installation chosen for {harness}")
            }
            Self::Folder(folder) => format!("the harness chosen for {folder}"),
        }
    }

    /// The field's value in `preferences`, as text to compare: the same
    /// value always gives the same text.
    pub(crate) fn value_in(&self, preferences: &Preferences) -> String {
        match self {
            Self::Pin(harness) => harness
                .index()
                .and_then(|index| preferences.harness_pins[index].as_ref())
                .map_or_else(String::new, |path| path.display().to_string()),
            Self::Folder(folder) => preferences
                .last_driver
                .get(folder)
                .map_or_else(String::new, |driver: &DriverSpec| format!("{driver:?}")),
        }
    }
}

/// Names `fields` for the person, joined.
pub(crate) fn names(fields: &[Critical]) -> String {
    let names: Vec<String> = fields.iter().map(Critical::name).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn each_field_has_its_own_key_and_value() {
        let pin = Critical::Pin(Harness::Codex);
        let folder = Critical::Folder("/work".into());
        assert_eq!(Critical::from_key(&pin.key()), Some(pin.clone()));
        assert_eq!(Critical::from_key(&folder.key()), Some(folder.clone()));
        let mut preferences = Preferences::default();
        let before = pin.value_in(&preferences);
        preferences.apply(Change::Sort(super::super::Sort::Created));
        assert_eq!(
            pin.value_in(&preferences),
            before,
            "unrelated changes leave it"
        );
        preferences.apply(Change::HarnessPin(
            Harness::Codex,
            Some(PathBuf::from("/bin/codex")),
        ));
        assert_eq!(pin.value_in(&preferences), "/bin/codex");
        assert_eq!(
            names(&[pin, folder]),
            "the installation chosen for Codex and the harness chosen for /work"
        );
    }
}

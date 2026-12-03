//! Local database and preferences locations.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use avcode_engine::{DiscoveryEnvironment, EngineConfig};
use avcode_events::{Harness, HarnessSet};

use crate::preferences::{Critical, Preferences};

mod preference_writer;
pub(crate) use preference_writer::Event as PreferenceEvent;
#[cfg(feature = "snapshots")]
pub(crate) use preference_writer::STALL as PREFERENCES_STALL;
use preference_writer::{Events, Intended, PreferenceWriter};

use crate::answer::Answer;

const MAX_PREFERENCE_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) struct LocalData {
    pub(crate) engine: EngineConfig,
    pub(crate) preferences: PreferenceFile,
}

pub(crate) fn local_config(directory: &Path, harnesses: HarnessSet) -> io::Result<LocalData> {
    let mut engine = config_at(directory)?;
    let preferences = PreferenceFile::open(directory.join("preferences"));
    if !harnesses.is_empty() {
        let mut inputs = DiscoveryEnvironment::from_process().checking(harnesses);
        for (harness, path) in Harness::KNOWN
            .into_iter()
            .zip(&preferences.value.harness_pins)
        {
            if let Some(path) = path {
                inputs = inputs.with_pin(harness, path.clone());
            }
        }
        engine = engine.discovery(inputs);
    }
    Ok(LocalData {
        engine,
        preferences,
    })
}

pub(crate) fn application_directory() -> io::Result<PathBuf> {
    let (root, development) = data_root()?;
    Ok(root.join(folder(development)))
}

fn data_root() -> io::Result<(PathBuf, bool)> {
    let home = std::env::home_dir().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "could not find the home directory")
    })?;
    // An optimized local build still uses development data.
    let installed = cfg!(all(feature = "installed", not(debug_assertions)));
    Ok((home.join("Library").join("Application Support"), !installed))
}

#[cfg(feature = "snapshots")]
pub(crate) fn config(data_root: &Path, development: bool) -> io::Result<EngineConfig> {
    config_at(&data_root.join(folder(development)))
}

fn config_at(directory: &Path) -> io::Result<EngineConfig> {
    fs::create_dir_all(directory)?;
    Ok(EngineConfig::default().database_path(database_path(directory)))
}

pub(crate) fn database_path(directory: &Path) -> PathBuf {
    directory.join("threads.sqlite3")
}

fn folder(development: bool) -> &'static str {
    if development { "avcode-dev" } else { "avcode" }
}

#[derive(Default)]
pub(crate) struct PreferenceFile {
    pub(crate) value: Preferences,
    /// The value as the file was opened: what a critical field is compared
    /// with until this session writes it.
    opened: Preferences,
    /// Writes the file off the window's thread; none when the file must
    /// be kept as found (unreadable, or from a newer version) or no
    /// writer could start.
    writer: Option<PreferenceWriter>,
    /// Why no writer exists: preferences are then not being saved.
    not_saving: Option<String>,
    /// Critical fields changed while nothing is saved.
    unsaved_without_writer: std::collections::BTreeSet<Critical>,
}

impl PreferenceFile {
    pub(crate) fn open(path: PathBuf) -> Self {
        let text = (|| {
            let mut text = String::new();
            fs::File::open(&path)?
                .take(MAX_PREFERENCE_BYTES + 1)
                .read_to_string(&mut text)?;
            if text.len() as u64 > MAX_PREFERENCE_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "preferences file is too large",
                ));
            }
            Ok::<_, io::Error>(text)
        })();
        match text {
            Ok(text) => match Preferences::decode(&text) {
                Some(value) => Self {
                    opened: value.clone(),
                    value,
                    ..Self::writing(path)
                },
                None => {
                    log::warn!(
                        "application preferences are incomplete or use an unsupported version"
                    );
                    Self::kept(
                        "the preferences file is damaged or from a newer avcode, and is kept as it is",
                    )
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::writing(path),
            Err(error) => {
                log::warn!("could not read application preferences: {error}");
                Self::kept(&format!("the preferences file can't be read ({error})"))
            }
        }
    }

    fn writing(path: PathBuf) -> Self {
        match PreferenceWriter::start(path) {
            Ok(writer) => Self {
                writer: Some(writer),
                ..Self::default()
            },
            Err(error) => {
                log::warn!("could not start the preferences writer: {error}");
                Self::kept(&format!("the preferences writer could not start ({error})"))
            }
        }
    }

    fn kept(why: &str) -> Self {
        Self {
            not_saving: Some(why.to_owned()),
            ..Self::default()
        }
    }

    /// Hands the current value to the writer; returns at once.
    pub(crate) fn save(&self) {
        if let Some(writer) = &self.writer {
            writer.save(self.value.encode());
        }
    }

    /// Hands over a change to a field that decides what runs: the field is
    /// pending while its value is not the one on disk, and a quit waits for
    /// it. With nothing being saved it stays unsaved unless it is back to
    /// the value in the file.
    pub(crate) fn save_critical(&mut self, field: Critical) {
        match &self.writer {
            Some(writer) => writer.save_critical(self.value.encode(), vec![self.intended(&field)]),
            None if field.value_in(&self.value) == field.value_in(&self.opened) => {
                self.unsaved_without_writer.remove(&field);
            }
            None => {
                self.unsaved_without_writer.insert(field);
            }
        }
    }

    fn intended(&self, field: &Critical) -> Intended {
        Intended {
            key: field.key(),
            value: field.value_in(&self.value),
            opened: field.value_in(&self.opened),
        }
    }

    /// Retry: writes the current value again for every field still pending.
    pub(crate) fn retry_critical(&mut self) {
        let fields: Vec<Intended> = self
            .unsaved_critical()
            .iter()
            .map(|field| self.intended(field))
            .collect();
        if let (Some(writer), false) = (&self.writer, fields.is_empty()) {
            writer.save_critical(self.value.encode(), fields);
        }
    }

    /// Every critical field not yet written. The one owner of what is
    /// pending: Settings, the quit choice and a shutdown all read it.
    pub(crate) fn unsaved_critical(&self) -> Vec<Critical> {
        match &self.writer {
            Some(writer) => writer
                .unsaved_critical()
                .iter()
                .filter_map(|key| Critical::from_key(key))
                .collect(),
            None => self.unsaved_without_writer.iter().cloned().collect(),
        }
    }

    /// The critical fields already right on disk that a write still
    /// running may replace with an earlier choice.
    pub(crate) fn replaceable_critical(&self) -> Vec<Critical> {
        self.writer.as_ref().map_or_else(Vec::new, |writer| {
            writer
                .replaceable_critical()
                .iter()
                .filter_map(|key| Critical::from_key(key))
                .collect()
        })
    }

    /// The last write failed, or nothing is being saved.
    pub(crate) fn failing(&self) -> bool {
        self.not_saving.is_some()
            || self.writer.is_none()
            || self
                .writer
                .as_ref()
                .is_some_and(|writer| writer.error().is_some())
    }

    /// Quit without waiting: a write not yet started is dropped; one the
    /// disk is already doing may still land. A value on disk stays.
    pub(crate) fn discard(&mut self) {
        if let Some(writer) = &self.writer {
            writer.cancel();
        }
        self.unsaved_without_writer.clear();
    }

    /// Why a critical change is not saved: the last write's error, or why
    /// nothing is being saved.
    pub(crate) fn unsaved_reason(&self) -> String {
        self.not_saving
            .clone()
            .or_else(|| self.writer.as_ref().and_then(PreferenceWriter::error))
            .unwrap_or_else(|| "the preferences file could not be written".into())
    }

    /// Why preferences are not being saved at all, if they are not.
    pub(crate) fn not_saving(&self) -> Option<&str> {
        self.not_saving.as_deref()
    }

    /// Answered once every change so far is written or failed; `None`
    /// when nothing is ever written.
    pub(crate) fn ask_flush(&self) -> Option<Answer<io::Result<()>>> {
        self.writer.as_ref().map(PreferenceWriter::ask_flush)
    }

    /// A failed save, once until one succeeds again, or a pending critical
    /// field that a write cleared.
    pub(crate) fn events(&self) -> Option<Events> {
        self.writer.as_ref().map(PreferenceWriter::events)
    }

    /// Saves and waits: for setup code off the window's thread and tests.
    #[cfg(any(test, feature = "snapshots"))]
    pub(crate) fn save_and_wait(&self) -> io::Result<()> {
        self.save();
        self.ask_flush().and_then(Answer::wait).unwrap_or(Ok(()))
    }
}

pub(crate) fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let staging = path.with_extension(format!("tmp-{}-{nonce}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&staging)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&staging, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(staging);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_and_installed_copies_have_separate_databases() {
        let root = Path::new("Application Support");
        assert_eq!(
            database_path(&root.join(folder(true))),
            root.join("avcode-dev/threads.sqlite3")
        );
        assert_eq!(
            database_path(&root.join(folder(false))),
            root.join("avcode/threads.sqlite3")
        );
    }

    #[test]
    fn preferences_reopen_and_incompatible_versions_are_preserved() -> io::Result<()> {
        use crate::preferences::Change;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("preferences");
        let mut prefs = PreferenceFile::open(path.clone());
        prefs.value.apply(Change::SidebarWidth(350));
        prefs.save_and_wait()?;
        assert_eq!(PreferenceFile::open(path.clone()).value, prefs.value);
        let future =
            prefs
                .value
                .encode()
                .replacen("avcode preferences 1", "avcode preferences 90", 1);
        fs::write(&path, &future)?;
        let mut prefs = PreferenceFile::open(path.clone());
        assert_eq!(prefs.value, Preferences::default());
        prefs.value.apply(Change::ToggleSidebar);
        prefs.save_and_wait()?;
        assert_eq!(fs::read_to_string(&path)?, future);
        Ok(())
    }

    #[test]
    fn a_torn_preferences_file_opens_with_defaults_and_keeps_its_bytes() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("preferences");
        let torn = "avcode preferences 1\nwidth\t350\nvisible\tfalse\ngrouping\tflat\nsort\tact";
        fs::write(&path, torn)?;
        let mut file = PreferenceFile::open(path.clone());
        assert_eq!(file.value, Preferences::default());
        file.value.apply(crate::preferences::Change::ToggleSidebar);
        file.save_and_wait()?;
        assert_eq!(fs::read_to_string(path)?, torn);
        Ok(())
    }

    #[test]
    fn two_immediate_changes_persist_in_application_order() -> io::Result<()> {
        use crate::preferences::{Appearance, Change};
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("preferences");
        let mut file = PreferenceFile::open(path.clone());
        file.value.apply(Change::Appearance(Appearance::Light));
        file.save();
        file.value.apply(Change::Appearance(Appearance::Dark));
        file.save_and_wait()?;
        assert_eq!(
            PreferenceFile::open(path).value.appearance,
            Appearance::Dark
        );
        Ok(())
    }
}

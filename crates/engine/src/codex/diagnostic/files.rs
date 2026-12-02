//! One private diagnostic directory and its durable stage and admission records.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::launch::Launch;
use super::{DiagnosticError, Result, VERSION};

const RECORD: &str = "stages.json";
const MAX_RECORD: u64 = 32 * 1024;

pub(super) struct Files {
    root: PathBuf,
    _lock: File,
    record: Record,
}

#[derive(Serialize, Deserialize)]
struct Record {
    format: u32,
    version: String,
    launch: serde_json::Value,
    checked: bool,
    handshake: bool,
    turns: Vec<Receipt>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Receipt {
    Uncertain,
    Accepted,
    Completed,
}

impl Files {
    pub(super) fn open(launch: &Launch, describe: bool) -> Result<Self> {
        let root = &launch.data;
        let create = if describe {
            match private_builder().create(root) {
                Ok(()) => true,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
                Err(error) => return Err(error.into()),
            }
        } else {
            false
        };
        check_private(root)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(create)
            .mode(0o600)
            .custom_flags(no_follow())
            .open(root.join("owner.lock"))?;
        check_file(&lock)?;
        lock.try_lock()
            .map_err(|_| DiagnosticError("This diagnostic directory is already in use."))?;
        let binding = serde_json::to_value(launch).map_err(|_| invalid_record())?;
        let record = if create {
            for name in ["work", "home", "tmp"] {
                private_builder().create(root.join(name))?;
            }
            Record {
                format: 1,
                version: VERSION.into(),
                launch: binding,
                checked: false,
                handshake: false,
                turns: Vec::new(),
            }
        } else {
            let record = read_record(root)?;
            if record.format != 1 || record.version != VERSION || record.launch != binding {
                return Err(DiagnosticError(
                    "This diagnostic was described for a different binary, release, or directory.",
                ));
            }
            record
        };
        for name in ["work", "home", "tmp"] {
            check_private(&root.join(name))?;
        }
        let files = Self {
            root: root.clone(),
            _lock: lock,
            record,
        };
        if create {
            files.save()?;
        }
        Ok(files)
    }

    pub(super) fn require_checked(&self) -> Result<()> {
        if self.record.checked {
            Ok(())
        } else {
            Err(DiagnosticError("Run the check stage before handshake."))
        }
    }

    pub(super) fn require_handshake(&self) -> Result<()> {
        if self.record.handshake {
            Ok(())
        } else {
            Err(DiagnosticError("Run a passing handshake before one-turn."))
        }
    }

    pub(super) fn pass_check(&mut self) -> Result<()> {
        self.record.checked = true;
        self.save()
    }

    pub(super) fn pass_handshake(&mut self) -> Result<()> {
        self.record.handshake = true;
        self.save()
    }

    pub(super) fn next_attempt(&self, acknowledge: bool) -> Result<usize> {
        match (self.record.turns.as_slice(), acknowledge) {
            ([], false) => Ok(1),
            ([Receipt::Uncertain], true) => Ok(2),
            ([Receipt::Uncertain], false) => Err(DiagnosticError(
                "Turn admission is uncertain. Reconcile possible work before using --acknowledge-uncertain.",
            )),
            ([], true) => Err(DiagnosticError(
                "There is no uncertain admission to acknowledge.",
            )),
            _ => Err(DiagnosticError(
                "This diagnostic has used its permitted turn attempts. Review its saved receipts.",
            )),
        }
    }

    pub(super) fn last_receipt(&self) -> Option<Receipt> {
        self.record.turns.last().copied()
    }

    pub(super) fn mark_uncertain(&mut self) -> Result<()> {
        self.record.turns.push(Receipt::Uncertain);
        self.save()
    }

    pub(super) fn mark_accepted(&mut self) -> Result<()> {
        self.update(Receipt::Uncertain, Receipt::Accepted)
    }

    pub(super) fn mark_completed(&mut self) -> Result<()> {
        self.update(Receipt::Accepted, Receipt::Completed)
    }

    pub(super) fn trace(&self, name: &str) -> Result<File> {
        Ok(OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(self.root.join(name))?)
    }

    fn update(&mut self, expected: Receipt, next: Receipt) -> Result<()> {
        let receipt = self
            .record
            .turns
            .last_mut()
            .filter(|receipt| **receipt == expected)
            .ok_or(DiagnosticError(
                "The diagnostic receipt changed unexpectedly.",
            ))?;
        *receipt = next;
        if let Err(error) = self.save() {
            if let Some(receipt) = self.record.turns.last_mut() {
                *receipt = expected;
            }
            return Err(error);
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        let record = serde_json::to_vec_pretty(&self.record).map_err(|_| invalid_record())?;
        if record.len() as u64 > MAX_RECORD {
            return Err(invalid_record());
        }
        file.write_all(&record)?;
        file.as_file().sync_all()?;
        file.persist(self.root.join(RECORD))
            .map_err(|error| error.error)?;
        File::open(&self.root)?.sync_all()?;
        Ok(())
    }
}

fn read_record(root: &Path) -> Result<Record> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(no_follow())
        .open(root.join(RECORD))?;
    check_file(&file)?;
    let mut bytes = Vec::new();
    file.take(MAX_RECORD + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(invalid_record());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid_record())
}

fn invalid_record() -> DiagnosticError {
    DiagnosticError("The diagnostic stage record is invalid.")
}

fn no_follow() -> i32 {
    (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32
}

fn private_builder() -> DirBuilder {
    let mut builder = DirBuilder::new();
    builder.mode(0o700);
    builder
}

fn check_private(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir()
        || metadata.uid() != rustix::process::geteuid().as_raw()
        || metadata.mode() & 0o077 != 0
    {
        return Err(DiagnosticError(
            "Diagnostic directories must be private, owner-only directories.",
        ));
    }
    Ok(())
}

fn check_file(file: &File) -> Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.uid() != rustix::process::geteuid().as_raw()
        || metadata.mode() & 0o077 != 0
    {
        return Err(DiagnosticError(
            "Diagnostic records must be private, owner-only regular files.",
        ));
    }
    Ok(())
}

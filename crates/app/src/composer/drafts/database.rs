//! Draft storage and the one-time import of the flat file.

use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use rusqlite::Connection;

use super::{Drafts, legacy, writer::Changes};

const VERSION: u32 = 3;
/// Rows an earlier avcode wrote that are not drafts: a setting left unsaved
/// at shutdown, and a name for the store. Nothing reads them: they are
/// removed when the store opens, and dropped from a recovery file.
pub(super) const OLD_SETTING: &str = "\0setting:";
pub(super) const OLD_STORE: &str = "\0store";

/// A row an earlier avcode wrote that is not a draft.
pub(super) fn old_row(key: &str) -> bool {
    key.starts_with(OLD_SETTING) || key == OLD_STORE
}

pub(super) fn open(path: &Path) -> io::Result<(Connection, Drafts)> {
    let database = path.with_extension("sqlite3");
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&database)
    {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let mut connection = Connection::open(database).map_err(io::Error::other)?;
    // The writer owns the retry deadline. SQLite's default wait is five seconds.
    connection
        .busy_timeout(std::time::Duration::ZERO)
        .map_err(io::Error::other)?;
    connection
        .pragma_update(None, "synchronous", "FULL")
        .map_err(io::Error::other)?;
    let version: u32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(io::Error::other)?;
    match version {
        0 => migrate(path, &mut connection)?,
        1 | 2 | VERSION => {}
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unknown draft schema",
            ));
        }
    }
    let mut drafts = read(&connection).map_err(io::Error::other)?;
    tidy(&mut connection, &mut drafts);
    if matches!(version, 1 | 2) {
        // Existing values are valid as-is. Version 3 adds recovery keys.
        connection
            .pragma_update(None, "user_version", VERSION)
            .map_err(io::Error::other)?;
    }
    Ok((connection, drafts))
}

fn migrate(path: &Path, connection: &mut Connection) -> io::Result<()> {
    let drafts = match legacy::read(path) {
        Ok(Some(drafts)) => drafts,
        Ok(None) => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unknown draft format",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Drafts::new(),
        Err(error) => return Err(error),
    };
    let transaction = connection.transaction().map_err(io::Error::other)?;
    transaction
        .execute_batch(
            "CREATE TABLE drafts (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;",
        )
        .map_err(io::Error::other)?;
    {
        let mut insert = transaction
            .prepare("INSERT INTO drafts VALUES (?1, ?2)")
            .map_err(io::Error::other)?;
        for (key, value) in drafts {
            insert
                .execute((key, value.as_ref()))
                .map_err(io::Error::other)?;
        }
    }
    transaction
        .pragma_update(None, "user_version", VERSION)
        .map_err(io::Error::other)?;
    transaction.commit().map_err(io::Error::other)
}

/// Drops the rows an earlier avcode wrote that are not drafts. Best
/// effort: a store that cannot be written still opens, and its old rows
/// are never shown.
fn tidy(connection: &mut Connection, drafts: &mut Drafts) {
    let old: Changes = drafts
        .keys()
        .filter(|key| old_row(key))
        .map(|key| (key.clone(), "".into()))
        .collect();
    if old.is_empty() {
        return;
    }
    if let Err(error) = write(connection, &old) {
        log::warn!("Could not remove old rows from the draft store: {error}");
    }
    drafts.retain(|key, _| !old.contains_key(key));
}

fn read(connection: &Connection) -> rusqlite::Result<Drafts> {
    let mut read = connection.prepare("SELECT key, value FROM drafts")?;
    read.query_map([], |row| {
        let key: String = row.get(0)?;
        let value: String = row.get(1)?;
        Ok((key, value.into()))
    })?
    .collect()
}

pub(super) fn write(connection: &mut Connection, changes: &Changes) -> rusqlite::Result<()> {
    let transaction = connection.transaction()?;
    {
        let mut upsert = transaction.prepare(
            "INSERT INTO drafts VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?;
        let mut remove = transaction.prepare("DELETE FROM drafts WHERE key = ?1")?;
        for (key, value) in changes {
            if value.is_empty() {
                remove.execute([key])?;
            } else {
                upsert.execute((key, value.as_ref()))?;
            }
        }
    }
    transaction.commit()
}

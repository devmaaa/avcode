//! Private scratch for replaying an old assignment with many answer fragments.

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::StorageError;

pub struct AssignmentScratch(Connection);

impl std::fmt::Debug for AssignmentScratch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssignmentScratch").finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct SavedFragment {
    pub index: i64,
    pub group: i64,
    pub item: Option<String>,
    pub state: Option<Vec<u8>>,
}

impl AssignmentScratch {
    pub fn open() -> Result<Self, StorageError> {
        // An anonymous SQLite file is removed automatically, including after
        // a crash. Its contents can always be rebuilt from the saved log.
        let connection = Connection::open("")?;
        connection.execute_batch(
            "PRAGMA cache_size = -256;
             PRAGMA journal_mode = OFF;
             PRAGMA synchronous = OFF;
             PRAGMA temp_store = FILE;
             CREATE TABLE fragments (ordinal INTEGER PRIMARY KEY, group_no INTEGER, item TEXT, state BLOB);
             CREATE INDEX fragments_by_item ON fragments (item, ordinal);",
        )?;
        Ok(Self(connection))
    }

    pub fn last(&self) -> Result<Option<SavedFragment>, StorageError> {
        Ok(self.0.prepare_cached(
            "SELECT ordinal, group_no, item, state FROM fragments ORDER BY ordinal DESC LIMIT 1"
        )?.query_row([], fragment).optional()?)
    }

    pub fn first(&self, item: &str) -> Result<Option<SavedFragment>, StorageError> {
        Ok(self.0.prepare_cached(
            "SELECT ordinal, group_no, item, state FROM fragments WHERE item = ?1 ORDER BY ordinal LIMIT 1"
        )?.query_row([item], fragment).optional()?)
    }

    pub fn push(&self, group: i64, item: Option<&str>, state: &[u8]) -> Result<(), StorageError> {
        self.0
            .prepare_cached("INSERT INTO fragments (group_no, item, state) VALUES (?1, ?2, ?3)")?
            .execute(params![group, item, state])?;
        Ok(())
    }

    pub fn update(&self, index: i64, state: Option<&[u8]>) -> Result<(), StorageError> {
        self.0
            .prepare_cached("UPDATE fragments SET state = ?2 WHERE ordinal = ?1")?
            .execute(params![index, state])?;
        Ok(())
    }

    pub fn clear(&self, item: &str) -> Result<(), StorageError> {
        self.0
            .prepare_cached(
                "UPDATE fragments SET state = NULL WHERE item = ?1 AND state IS NOT NULL",
            )?
            .execute([item])?;
        Ok(())
    }

    pub fn retract(&self, item: &str) -> Result<(), StorageError> {
        self.0
            .prepare_cached("DELETE FROM fragments WHERE item = ?1")?
            .execute([item])?;
        Ok(())
    }

    pub fn last_group(
        &self,
        mut observe: impl FnMut(&[u8]) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let mut statement = self.0.prepare_cached(
            "SELECT state FROM fragments WHERE group_no = (
                SELECT group_no FROM fragments WHERE state IS NOT NULL ORDER BY ordinal DESC LIMIT 1
             ) AND state IS NOT NULL ORDER BY ordinal",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            observe(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?)?;
        }
        Ok(())
    }
}

fn fragment(row: &Row<'_>) -> rusqlite::Result<SavedFragment> {
    Ok(SavedFragment {
        index: row.get(0)?,
        group: row.get(1)?,
        item: row.get(2)?,
        state: row.get(3)?,
    })
}

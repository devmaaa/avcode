//! Saved harness catalogues, one row per catalogue key.
//!
//! A catalogue is what a harness last reported about itself. It is kept so
//! the app can offer the models before the harness starts again. A row that
//! cannot be read is skipped: the harness reports its catalogue again the
//! next time it starts.

use avcode_events::{CatalogueKey, HarnessCatalogue};
use rusqlite::params;

use crate::{StorageError, Store};

impl Store {
    /// Every saved catalogue that can still be read, in key order.
    pub fn harness_catalogues(&self) -> Result<Vec<HarnessCatalogue>, StorageError> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT catalogue_json FROM harness_catalogues ORDER BY key_json")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut catalogues = Vec::new();
        for json in rows {
            if let Ok(catalogue) = serde_json::from_str::<HarnessCatalogue>(&json?)
                && catalogue.key != CatalogueKey::Unknown
            {
                catalogues.push(catalogue);
            }
        }
        Ok(catalogues)
    }

    /// Replaces the saved catalogue with the same key.
    pub fn save_harness_catalogue(
        &mut self,
        catalogue: &HarnessCatalogue,
    ) -> Result<(), StorageError> {
        self.connection
            .prepare_cached(
                "INSERT INTO harness_catalogues (key_json, catalogue_json) VALUES (?1, ?2)
                 ON CONFLICT (key_json) DO UPDATE SET catalogue_json = excluded.catalogue_json",
            )?
            .execute(params![
                serde_json::to_string(&catalogue.key)?,
                serde_json::to_string(catalogue)?,
            ])?;
        Ok(())
    }

    /// Forgets a saved catalogue. Removing one that is not saved does nothing.
    pub fn remove_harness_catalogue(&mut self, key: &CatalogueKey) -> Result<(), StorageError> {
        self.connection
            .prepare_cached("DELETE FROM harness_catalogues WHERE key_json = ?1")?
            .execute([serde_json::to_string(key)?])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use avcode_events::{CatalogueModel, Harness};

    use super::*;

    fn codex(version: &str) -> HarnessCatalogue {
        let mut catalogue = HarnessCatalogue::empty(CatalogueKey::Harness {
            harness: Harness::Codex,
        });
        catalogue.models.push(CatalogueModel {
            id: "large".into(),
            label: "Large".into(),
            description: None,
            reasoning_levels: None,
            default_reasoning_level: None,
        });
        catalogue.harness_version = Some(version.into());
        catalogue
    }

    #[test]
    fn a_saved_catalogue_is_replaced_read_back_and_removed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("threads.sqlite");
        let mut store = Store::open(&path).unwrap();
        store.save_harness_catalogue(&codex("0.171.0")).unwrap();
        store.save_harness_catalogue(&codex("0.172.0")).unwrap();
        drop(store);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.harness_catalogues().unwrap(), [codex("0.172.0")]);
        store.remove_harness_catalogue(&codex("x").key).unwrap();
        store.remove_harness_catalogue(&codex("x").key).unwrap();
        assert!(store.harness_catalogues().unwrap().is_empty());
    }

    #[test]
    fn an_unreadable_or_unknown_row_is_skipped() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(directory.path().join("threads.sqlite")).unwrap();
        store
            .connection
            .execute_batch(
                r#"INSERT INTO harness_catalogues VALUES ('broken', 'not json');
                   INSERT INTO harness_catalogues VALUES ('later', '{"key":{"type":"remote"}}');"#,
            )
            .unwrap();
        store.save_harness_catalogue(&codex("0.171.0")).unwrap();
        assert_eq!(store.harness_catalogues().unwrap(), [codex("0.171.0")]);
    }
}

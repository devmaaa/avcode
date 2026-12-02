//! Saving the catalogues of installed harnesses. In-memory engines keep them
//! for their own lifetime only.

use avcode_events::{CatalogueKey, HarnessCatalogue};

use super::ThreadStore;
use super::backend::{Backend, Tables};
use super::writer::retry_locked;
use crate::thread_log::LogError;

impl ThreadStore {
    pub(crate) async fn harness_catalogues(&self) -> Result<Vec<HarnessCatalogue>, LogError> {
        self.ask(|store| store.harness_catalogues()).await
    }

    pub(crate) async fn save_harness_catalogue(
        &self,
        catalogue: HarnessCatalogue,
    ) -> Result<(), LogError> {
        self.ask(move |store| store.save_harness_catalogue(catalogue))
            .await
    }

    pub(crate) async fn remove_harness_catalogue(&self, key: CatalogueKey) -> Result<(), LogError> {
        self.ask(move |store| store.remove_harness_catalogue(&key))
            .await
    }
}

impl Backend {
    fn harness_catalogues(&self) -> Result<Vec<HarnessCatalogue>, LogError> {
        match &self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.harness_catalogues())?),
            Tables::Memory(memory) => Ok(memory.catalogues.clone()),
        }
    }

    fn save_harness_catalogue(&mut self, catalogue: HarnessCatalogue) -> Result<(), LogError> {
        match &mut self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.save_harness_catalogue(&catalogue))?),
            Tables::Memory(memory) => {
                memory.catalogues.retain(|saved| saved.key != catalogue.key);
                memory.catalogues.push(catalogue);
                Ok(())
            }
        }
    }

    fn remove_harness_catalogue(&mut self, key: &CatalogueKey) -> Result<(), LogError> {
        match &mut self.tables {
            Tables::Disk(store) => Ok(retry_locked(|| store.remove_harness_catalogue(key))?),
            Tables::Memory(memory) => {
                memory.catalogues.retain(|saved| saved.key != *key);
                Ok(())
            }
        }
    }
}

//! The harness catalogue: the models and reasoning levels a harness offers,
//! and the person's model choice for a thread.
//!
//! A catalogue for an installed harness holds only what that harness itself
//! reported through its protocol. avcode ships no list of a provider's models;
//! before a harness has reported anything its catalogue is empty and a thread
//! runs on the harness default.

use serde::{Deserialize, Serialize};

use crate::{Harness, LoginState};

/// Which catalogue this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CatalogueKey {
    /// What an installed harness reported about itself.
    Harness { harness: Harness },
    /// Prepared data standing in for a harness: the models a delegated thread
    /// on prepared data can run as.
    Prepared { harness: Harness },
    /// The scripted driver's demo models, shared by every script.
    Scripted,
    /// A key written by a newer avcode.
    #[serde(other)]
    Unknown,
}

/// The models and reasoning levels one harness offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessCatalogue {
    pub key: CatalogueKey,
    /// In the harness's own order.
    #[serde(default)]
    pub models: Vec<CatalogueModel>,
    /// The model the harness uses when none is chosen, when it says which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// Every level any model accepts, lowest first.
    #[serde(default)]
    pub reasoning_levels: Vec<ReasoningLevel>,
    /// The level the harness uses when none is chosen, when it says which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_reasoning_level: Option<String>,
    /// The release of the harness that reported this catalogue, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_version: Option<String>,
    /// When the harness reported it, in milliseconds since the Unix epoch.
    #[serde(default)]
    pub reported_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<CatalogueInstallation>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
}

/// The local installation facts under which a catalogue was reported.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CatalogueInstallation {
    pub file: String,
    pub login: Option<LoginState>,
}

impl CatalogueInstallation {
    pub fn changed_from(&self, previous: &Self) -> bool {
        self.file != previous.file
            || (self.login.is_some() && previous.login.is_some() && self.login != previous.login)
    }
}

/// One model a harness offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogueModel {
    /// The value the harness takes back when the model is chosen.
    pub id: String,
    /// The name to show.
    #[serde(default)]
    pub label: String,
    /// A short description, as the harness gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The level ids this model accepts, when the harness says so. Absent
    /// means every level in the catalogue; empty means the model takes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_levels: Option<Vec<String>>,
    /// The level this model starts at, when the harness says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_reasoning_level: Option<String>,
}

/// One step of reasoning effort a harness offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningLevel {
    /// The value the harness takes back when the level is chosen.
    pub id: String,
    /// The word to show beside the Pip Meter.
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl HarnessCatalogue {
    /// A catalogue with nothing reported yet.
    pub fn empty(key: CatalogueKey) -> Self {
        Self {
            key,
            models: Vec::new(),
            default_model: None,
            reasoning_levels: Vec::new(),
            default_reasoning_level: None,
            harness_version: None,
            reported_at_ms: 0,
            installation: None,
            stale: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty() && self.reasoning_levels.is_empty()
    }

    pub fn model(&self, id: &str) -> Option<&CatalogueModel> {
        self.models.iter().find(|model| model.id == id)
    }

    /// The levels a model accepts, lowest first. With no model, or one the
    /// catalogue does not list, every level of the catalogue.
    pub fn levels_for(&self, model: Option<&str>) -> Vec<&ReasoningLevel> {
        let accepted = model
            .and_then(|id| self.model(id))
            .and_then(|model| model.reasoning_levels.as_ref());
        self.reasoning_levels
            .iter()
            .filter(|level| accepted.is_none_or(|ids| ids.contains(&level.id)))
            .collect()
    }

    /// The level a model starts at: its own default, else the catalogue's.
    pub fn default_level_for(&self, model: Option<&str>) -> Option<&str> {
        model
            .and_then(|id| self.model(id))
            .and_then(|model| model.default_reasoning_level.as_deref())
            .or(self.default_reasoning_level.as_deref())
    }
}

/// The person's choice of model and reasoning level for a thread. `None`
/// leaves the choice to the harness.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelChoice {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_level: Option<String>,
}

impl ModelChoice {
    /// Both left to the harness.
    pub fn is_harness_default(&self) -> bool {
        self.model.is_none() && self.reasoning_level.is_none()
    }
}

/// Why a harness did not take a chosen model or reasoning level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelChoiceRefusal {
    /// The harness does not know the value.
    UnknownValue,
    /// The harness knows the value and refused it, for example because the
    /// account or a setting does not allow it.
    Refused,
    /// The harness offers no way to choose this.
    Unsupported,
    /// The harness did not answer in time.
    NoAnswer,
    /// Anything else, including reasons written by a newer avcode.
    #[default]
    #[serde(other)]
    Unknown,
}

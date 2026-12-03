//! Maps avcode permission modes to the modes advertised by an ACP session.

use avcode_events::PermissionMode;
use serde_json::{Value, json};

use super::connection::{Connection, Inbox};
use super::error::Error;

const LEGACY: &str = "session/set_mode";
const CONFIG: &str = "session/set_config_option";

#[derive(Clone, Copy, Debug)]
pub(super) struct Names {
    pub(super) ask: &'static str,
    pub(super) edits: &'static str,
    pub(super) auto: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub(super) mode: PermissionMode,
    pub(super) id: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Offer {
    config: Option<String>,
    available: Vec<String>,
    pub(super) current: Option<String>,
}

pub(super) struct Change {
    pub(super) id: i64,
    pub(super) target: Selection,
    pub(super) method: &'static str,
    pub(super) observation: Observation,
}

impl Change {
    pub(super) fn observe(
        &mut self,
        offer: &Offer,
        names: Names,
        update: &Value,
    ) -> Result<(), Error> {
        self.observation
            .observe(offer, self.method, names, self.target, update);
        if self.observation.unsafe_report {
            return Err(Error::ModeMismatch);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Observation {
    current: Option<String>,
    unsafe_report: bool,
}

impl Observation {
    fn observe(
        &mut self,
        offer: &Offer,
        method: &str,
        names: Names,
        target: Selection,
        update: &Value,
    ) {
        let id = match (method, update["sessionUpdate"].as_str()) {
            (LEGACY, Some("current_mode_update")) => update["currentModeId"].as_str(),
            (CONFIG, Some("config_option_update")) => offer.reported_config_mode(update),
            _ => return,
        };
        if let Some(id) = id.filter(|id| target.effective(names, id).is_some()) {
            self.current = Some(id.to_owned());
        } else {
            self.unsafe_report = true;
        }
    }
}

impl Selection {
    fn effective(self, names: Names, id: &str) -> Option<PermissionMode> {
        if id == self.id {
            Some(self.mode)
        } else {
            names.announced(id).filter(|mode| *mode < self.mode)
        }
    }
}

impl Names {
    pub(super) fn select(self, requested: PermissionMode, offered: &[String]) -> Option<Selection> {
        use PermissionMode as Mode;
        let mode = match requested {
            Mode::Unknown | Mode::ReadOnly => return None,
            _ if requested >= Mode::AutoReview && offered.iter().any(|id| id == self.auto) => {
                Mode::AutoReview
            }
            _ if requested >= Mode::AcceptEdits && offered.iter().any(|id| id == self.edits) => {
                Mode::AcceptEdits
            }
            _ => Mode::Ask,
        };
        let id = match mode {
            Mode::Unknown | Mode::ReadOnly | Mode::Ask => self.ask,
            Mode::AcceptEdits => self.edits,
            Mode::AutoReview | Mode::FullAccess => self.auto,
        };
        offered
            .iter()
            .any(|offered| offered == id)
            .then_some(Selection { mode, id })
    }

    pub(super) fn announced(self, id: &str) -> Option<PermissionMode> {
        if id == self.ask {
            Some(PermissionMode::Ask)
        } else if id == self.edits {
            Some(PermissionMode::AcceptEdits)
        } else if id == self.auto {
            Some(PermissionMode::AutoReview)
        } else {
            None
        }
    }
}

impl Offer {
    pub(super) fn parse(result: &Value) -> Self {
        if let Some(option) = config_option(result) {
            return Self {
                config: option["id"].as_str().map(str::to_owned),
                available: values(&option["options"]),
                current: option["currentValue"].as_str().map(str::to_owned),
            };
        }
        let modes = &result["modes"];
        Self {
            config: None,
            available: modes["availableModes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|mode| mode["id"].as_str().map(str::to_owned))
                .collect(),
            current: modes["currentModeId"].as_str().map(str::to_owned),
        }
    }

    pub(super) fn select(&self, names: Names, requested: PermissionMode) -> Option<Selection> {
        names.select(requested, &self.available)
    }

    pub(super) fn is_verified(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|value| self.available.contains(value))
    }

    pub(super) fn observe_setup(&mut self, update: &Value) -> Result<(), Error> {
        match update["sessionUpdate"].as_str() {
            Some("current_mode_update") if self.config.is_none() => {
                let id = update["currentModeId"]
                    .as_str()
                    .filter(|id| crate::catalogue::valid_id(id))
                    .ok_or(Error::ModeMismatch)?;
                if self.available.is_empty() {
                    self.available.push(id.to_owned());
                }
                if !self.available.iter().any(|mode| mode == id) {
                    return Err(Error::ModeMismatch);
                }
                self.announce_legacy(id.to_owned());
            }
            Some("config_option_update") => {
                self.apply_configuration(update)?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn verify_before_prompt(
        &mut self,
        names: Names,
        held: PermissionMode,
        update: &Value,
    ) -> Result<(), Error> {
        let id = if update["sessionUpdate"] == "current_mode_update" {
            Some(
                update["currentModeId"]
                    .as_str()
                    .ok_or(Error::ModeMismatch)?,
            )
        } else if config_option(update).is_some() {
            self.apply_configuration(update)?;
            if !self.is_verified() {
                return Err(Error::ModeMismatch);
            }
            self.current.as_deref()
        } else if update["configOptions"].is_array() && self.config.is_some() {
            return Err(Error::ModeMismatch);
        } else {
            None
        };
        if let Some(id) = id
            && names.announced(id).is_none_or(|mode| mode > held)
        {
            return Err(Error::ModeMismatch);
        }
        Ok(())
    }

    pub(super) fn apply_configuration(&mut self, update: &Value) -> Result<bool, Error> {
        let Some(config) = config_option(update) else {
            return if self.config.is_some() {
                Err(Error::NoPermissionMode)
            } else {
                Ok(false)
            };
        };
        config["currentValue"]
            .as_str()
            .ok_or(Error::NoPermissionMode)?;
        let next = Self::parse(update);
        let changed = *self != next;
        *self = next;
        Ok(changed)
    }

    pub(super) fn announce_legacy(&mut self, id: String) -> bool {
        if self.config.is_some() || self.current.as_ref() == Some(&id) {
            return false;
        }
        self.current = Some(id);
        true
    }

    pub(super) async fn set(
        &mut self,
        connection: &mut Connection,
        inbox: &mut Inbox,
        session: &str,
        names: Names,
        target: Selection,
    ) -> Result<PermissionMode, Error> {
        let (method, params) = self.request(session, target);
        let mut observation = Observation::default();
        let result = inbox
            .control_observing(connection, method, params, |params| {
                if params["sessionId"] == session {
                    observation.observe(self, method, names, target, &params["update"]);
                }
            })
            .await?;
        let confirmed = self.confirm(names, target, &result, &observation)?;
        inbox.remember_configuration_reply(session, &result);
        Ok(confirmed)
    }

    pub(super) fn change(
        &self,
        connection: &mut Connection,
        session: &str,
        target: Selection,
    ) -> (Change, Value) {
        let (method, params) = self.request(session, target);
        let (id, message) = connection.next_request(method, params);
        (
            Change {
                id,
                target,
                method,
                observation: Observation::default(),
            },
            message,
        )
    }

    fn request(&self, session: &str, target: Selection) -> (&'static str, Value) {
        if let Some(config) = &self.config {
            (
                CONFIG,
                json!({
                    "sessionId": session, "configId": config, "value": target.id,
                }),
            )
        } else {
            (LEGACY, json!({ "sessionId": session, "modeId": target.id }))
        }
    }

    fn reported_config_mode<'a>(&self, update: &'a Value) -> Option<&'a str> {
        let config = config_option(update)?;
        let id = config["currentValue"].as_str()?;
        (config["id"].as_str() == self.config.as_deref()
            && values(&config["options"]).iter().any(|value| value == id))
        .then_some(id)
    }

    pub(super) fn confirm(
        &mut self,
        names: Names,
        target: Selection,
        result: &Value,
        observation: &Observation,
    ) -> Result<PermissionMode, Error> {
        if !result.is_object() || observation.unsafe_report {
            return Err(Error::ModeMismatch);
        }
        if let Some(config) = &self.config {
            let next = Self::parse(result);
            let id = next.current.as_ref().ok_or(Error::ModeMismatch)?;
            if next.config.as_ref() != Some(config)
                || !next.available.contains(id)
                || observation
                    .current
                    .as_ref()
                    .is_some_and(|reported| reported != id)
            {
                return Err(Error::ModeMismatch);
            }
            let held = target.effective(names, id).ok_or(Error::ModeMismatch)?;
            *self = next;
            Ok(held)
        } else {
            // The v1 legacy result is an empty object.
            let id = observation.current.as_deref().unwrap_or(target.id);
            let held = target.effective(names, id).ok_or(Error::ModeMismatch)?;
            self.current = Some(id.to_owned());
            Ok(held)
        }
    }
}

fn config_option(value: &Value) -> Option<&Value> {
    let options = value["configOptions"].as_array()?;
    let selects = || {
        options.iter().filter(|option| {
            option["type"] == "select" && option["id"].as_str().is_some_and(|id| !id.is_empty())
        })
    };
    selects()
        .find(|option| option["category"] == "mode")
        .or_else(|| selects().find(|option| option["id"] == "mode"))
}

fn values(options: &Value) -> Vec<String> {
    options
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| {
            if let Some(group) = item["options"].as_array() {
                group.iter().collect::<Vec<_>>()
            } else {
                vec![item]
            }
        })
        .filter_map(|item| item["value"].as_str().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionMode::{AcceptEdits, Ask, AutoReview, FullAccess, ReadOnly, Unknown};

    #[test]
    fn each_mode_uses_the_closest_narrower_advertised_option() {
        let names = crate::acp::config::ANTIGRAVITY.modes;
        for (requested, offered, expected) in [
            (ReadOnly, &["default"][..], None),
            (Unknown, &["default"], None),
            (Ask, &["default", "auto"], Some((Ask, "default"))),
            (
                AcceptEdits,
                &["default", "accept-edits"],
                Some((AcceptEdits, "accept-edits")),
            ),
            (AcceptEdits, &["default", "auto"], Some((Ask, "default"))),
            (AutoReview, &["auto"], Some((AutoReview, "auto"))),
            (
                AutoReview,
                &["accept-edits"],
                Some((AcceptEdits, "accept-edits")),
            ),
            (FullAccess, &["auto"], Some((AutoReview, "auto"))),
            (FullAccess, &["default"], Some((Ask, "default"))),
            (FullAccess, &["yolo"], None),
            (Ask, &["accept-edits", "auto"], None),
            (ReadOnly, &[], None),
        ] {
            let ids = offered.iter().map(|id| id.to_string()).collect::<Vec<_>>();
            assert_eq!(
                names
                    .select(requested, &ids)
                    .map(|selection| (selection.mode, selection.id)),
                expected
            );
        }
    }
}

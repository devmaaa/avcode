//! Harness and model selections that can be exercised on prepared data.

use avcode_events::{DelegationSelection, DriverSpec, Harness};

#[derive(Debug)]
pub(crate) struct Catalogue {
    scripted: Vec<Target>,
    explicit: Vec<Target>,
}

#[derive(Debug)]
pub(crate) struct Target {
    pub selection: DelegationSelection,
    pub driver: DriverSpec,
}

impl Default for Catalogue {
    fn default() -> Self {
        let mut catalogue = Self {
            scripted: Vec::new(),
            explicit: Vec::new(),
        };
        for (harness, model, script) in [
            (Harness::Codex, "prepared-review", "delegation-review-child"),
            (
                Harness::ClaudeCode,
                "prepared-tests",
                "delegation-failed-child",
            ),
            (
                Harness::Antigravity,
                "prepared-wait",
                "delegation-waiting-child",
            ),
            (
                Harness::Codex,
                crate::scripted::questions::MODEL,
                crate::scripted::questions::CHILD,
            ),
        ] {
            register(
                &mut catalogue.scripted,
                harness,
                model.to_owned(),
                script.to_owned(),
            );
        }
        catalogue
    }
}

impl Catalogue {
    pub(crate) fn register(&mut self, harness: Harness, model: String, script: String) {
        register(&mut self.scripted, harness, model.clone(), script.clone());
        register(&mut self.explicit, harness, model, script);
    }

    pub(crate) fn targets(&self, parent: &DriverSpec) -> &[Target] {
        match parent {
            DriverSpec::Scripted { .. } => &self.scripted,
            DriverSpec::Unknown => &[],
            _ => &self.explicit,
        }
    }
}

fn register(targets: &mut Vec<Target>, harness: Harness, model: String, script: String) {
    let selection = DelegationSelection { harness, model };
    let driver = DriverSpec::Scripted { script };
    if let Some(target) = targets
        .iter_mut()
        .find(|target| target.selection == selection)
    {
        target.driver = driver;
    } else {
        targets.push(Target { selection, driver });
    }
}

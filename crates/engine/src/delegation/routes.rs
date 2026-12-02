//! How the engine launches a delegated selection on prepared data. The models
//! a harness offers come from its harness catalogue; a route only says which
//! prepared script plays a selection.

use avcode_events::{
    CatalogueKey, CatalogueModel, DelegationSelection, DriverSpec, Harness, HarnessCatalogue,
};

#[derive(Debug)]
pub(crate) struct Routes {
    routes: Vec<Route>,
}

#[derive(Debug)]
pub(crate) struct Route {
    pub selection: DelegationSelection,
    pub driver: DriverSpec,
    /// Registered through the engine configuration, so also available to
    /// parents on a harness driver.
    explicit: bool,
}

impl Default for Routes {
    fn default() -> Self {
        let mut routes = Self { routes: Vec::new() };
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
            routes.add(harness, model.to_owned(), script.to_owned(), false);
        }
        routes
    }
}

impl Routes {
    pub(crate) fn register(&mut self, harness: Harness, model: String, script: String) {
        self.add(harness, model, script, true);
    }

    fn add(&mut self, harness: Harness, model: String, script: String, explicit: bool) {
        let selection = DelegationSelection { harness, model };
        let driver = DriverSpec::Scripted { script };
        if let Some(route) = self
            .routes
            .iter_mut()
            .find(|route| route.selection == selection)
        {
            route.driver = driver;
            route.explicit |= explicit;
        } else {
            self.routes.push(Route {
                selection,
                driver,
                explicit,
            });
        }
    }

    /// The routes a parent on this driver can launch, in registration order.
    pub(crate) fn usable<'a>(&'a self, parent: &'a DriverSpec) -> impl Iterator<Item = &'a Route> {
        self.routes.iter().filter(move |route| match parent {
            DriverSpec::Scripted { .. } => true,
            DriverSpec::Unknown => false,
            _ => route.explicit,
        })
    }

    pub(crate) fn find<'a>(
        &'a self,
        parent: &'a DriverSpec,
        selection: &DelegationSelection,
    ) -> Option<&'a Route> {
        self.usable(parent)
            .find(|route| route.selection == *selection)
    }

    /// One prepared catalogue per harness with a route: its models in route
    /// order, the first one the default.
    pub(crate) fn prepared_catalogues(&self) -> Vec<HarnessCatalogue> {
        let mut catalogues: Vec<HarnessCatalogue> = Vec::new();
        for route in &self.routes {
            let harness = route.selection.harness;
            let key = CatalogueKey::Prepared { harness };
            let index = match catalogues.iter().position(|catalogue| catalogue.key == key) {
                Some(index) => index,
                None => {
                    catalogues.push(HarnessCatalogue::empty(key));
                    catalogues.len() - 1
                }
            };
            let catalogue = &mut catalogues[index];
            let id = route.selection.model.clone();
            catalogue.default_model.get_or_insert_with(|| id.clone());
            catalogue.models.push(CatalogueModel {
                label: id.clone(),
                id,
                description: None,
                reasoning_levels: None,
                default_reasoning_level: None,
            });
        }
        catalogues
    }
}

/// The models a parent can delegate to on one harness: the catalogue's models
/// that have a route, in catalogue order, and the default among them.
pub(crate) fn targets(
    catalogue: Option<&HarnessCatalogue>,
    routable: impl Fn(&str) -> bool,
) -> (Vec<String>, Option<String>) {
    let Some(catalogue) = catalogue else {
        return (Vec::new(), None);
    };
    let models: Vec<String> = catalogue
        .models
        .iter()
        .map(|model| model.id.clone())
        .filter(|id| routable(id))
        .collect();
    let default = catalogue
        .default_model
        .clone()
        .filter(|id| models.contains(id))
        .or_else(|| models.first().cloned());
    (models, default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_catalogues_list_each_harness_models_in_route_order() {
        let mut routes = Routes::default();
        routes.register(Harness::Codex, "extra".into(), "script".into());
        let catalogues = routes.prepared_catalogues();
        let codex = catalogues
            .iter()
            .find(|catalogue| {
                catalogue.key
                    == CatalogueKey::Prepared {
                        harness: Harness::Codex,
                    }
            })
            .unwrap();
        let ids: Vec<_> = codex.models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "prepared-review",
                crate::scripted::questions::MODEL,
                "extra"
            ]
        );
        assert_eq!(codex.default_model.as_deref(), Some("prepared-review"));
    }

    #[test]
    fn a_harness_parent_launches_only_registered_routes() {
        let mut routes = Routes::default();
        routes.register(Harness::Codex, "prepared-review".into(), "own".into());
        let scripted = DriverSpec::Scripted {
            script: "parent".into(),
        };
        assert_eq!(routes.usable(&scripted).count(), 4);
        let real: Vec<_> = routes.usable(&DriverSpec::Codex).collect();
        assert_eq!(real.len(), 1);
        assert_eq!(
            real[0].driver,
            DriverSpec::Scripted {
                script: "own".into()
            }
        );
        assert_eq!(routes.usable(&DriverSpec::Unknown).count(), 0);
    }

    #[test]
    fn targets_follow_the_catalogue_and_its_default() {
        let mut catalogue = HarnessCatalogue::empty(CatalogueKey::Prepared {
            harness: Harness::Codex,
        });
        for id in ["a", "b", "c"] {
            catalogue.models.push(CatalogueModel {
                id: id.into(),
                label: id.into(),
                description: None,
                reasoning_levels: None,
                default_reasoning_level: None,
            });
        }
        catalogue.default_model = Some("b".into());
        for (routable, models, default) in [
            (&["a", "b", "c"][..], &["a", "b", "c"][..], Some("b")),
            (&["c", "a"], &["a", "c"], Some("a")),
            (&[], &[], None),
        ] {
            let (found, chosen) = targets(Some(&catalogue), |id| routable.contains(&id));
            assert_eq!(found, models);
            assert_eq!(chosen.as_deref(), default);
        }
        assert_eq!(targets(None, |_| true), (Vec::new(), None));
    }
}

//! The harness shelf's content from the window's state: which catalogue each
//! tab shows, what the dock's thread or draft has chosen, the rows the list
//! draws and the keyboard walks, and the levels the Pip Meter shows.

use avcode_engine::Script;
use avcode_events::{CatalogueKey, DriverSpec, HarnessCatalogue, ModelChoice, ThreadId};

use super::super::WorkspaceView;
use crate::catalogues;
use crate::composer::dock::harness_tab::{HarnessTab, ShelfTab};
use crate::composer::dock::meter::{self, Meter};
use crate::composer::dock::models::{self, ModelRow, Source};
use crate::composer::dock::shelf::{Pick, Row};
use crate::discovery::{self, Availability};
use crate::thread::model_choice::Refusal;

/// What the dock's thread or draft says about its model.
pub(in crate::view) struct DockModels {
    /// The dock's own harness tab and the catalogue it uses there.
    pub(in crate::view) own: HarnessTab,
    pub(in crate::view) key: CatalogueKey,
    pub(in crate::view) choice: ModelChoice,
    /// What the harness reported in use; nothing on the New Thread screen.
    pub(in crate::view) reported_model: Option<String>,
    pub(in crate::view) reported_level: Option<String>,
    pub(in crate::view) refusal: Option<Refusal>,
    pub(in crate::view) saving: bool,
    /// A turn began since the choice was recorded.
    pub(in crate::view) offered: bool,
    /// The open thread, or none on the New Thread screen.
    pub(in crate::view) thread: Option<ThreadId>,
    /// Whether a pick can take effect: the harness can run here.
    pub(in crate::view) usable: bool,
}

/// What the reasoning column shows, and for which model.
pub(in crate::view) struct MeterView {
    pub(in crate::view) tab: HarnessTab,
    pub(in crate::view) model: Option<String>,
    pub(in crate::view) meter: Meter,
}

impl WorkspaceView {
    /// The harness where the dock is: the draft's choice or the thread's.
    pub(in crate::view) fn dock_driver(&self) -> Option<DriverSpec> {
        match &self.new_thread.draft {
            Some(draft) => draft.driver.clone(),
            None => self
                .active_index()
                .map(|index| self.tabs[index].info.driver.clone()),
        }
    }

    /// The tab the harness shelf shows: the person's choice, else the tab
    /// of the harness in use.
    pub(in crate::view) fn shelf_tab(&self) -> ShelfTab {
        self.dock.tab.unwrap_or_else(|| {
            ShelfTab::Harness(
                self.dock_driver()
                    .map_or(HarnessTab::Demos, |driver| HarnessTab::of(&driver)),
            )
        })
    }

    pub(in crate::view) fn dock_models(&self) -> Option<DockModels> {
        if let Some(draft) = &self.new_thread.draft {
            let driver = draft.driver.as_ref()?;
            return Some(DockModels {
                own: HarnessTab::of(driver),
                key: catalogues::key_for(driver, None),
                choice: draft.choice.clone(),
                reported_model: None,
                reported_level: None,
                refusal: None,
                saving: false,
                offered: false,
                thread: None,
                usable: true,
            });
        }
        let tab = &self.tabs[self.active_index()?];
        let summary = self.summary(&tab.info.id);
        let copy = tab.copy.borrow();
        let state = copy.models();
        let pending = self.dock.model_picks.get(&tab.info.id);
        Some(DockModels {
            own: HarnessTab::of(&tab.info.driver),
            key: catalogues::key_for(
                &tab.info.driver,
                summary.and_then(|thread| thread.delegated_harness),
            ),
            choice: pending
                .map(|pick| pick.choice.clone())
                .or_else(|| {
                    state
                        .choice
                        .clone()
                        .filter(|_| tab.history.is_current(copy.last_seq()))
                })
                .or_else(|| summary.map(|thread| thread.model_choice.clone()))
                .unwrap_or_default(),
            reported_model: copy
                .model()
                .map(str::to_owned)
                .or_else(|| summary.and_then(|thread| thread.model.clone())),
            reported_level: state
                .reported_level
                .clone()
                .or_else(|| summary.and_then(|thread| thread.reasoning_level.clone())),
            refusal: if pending.is_none() {
                state.refusal.clone()
            } else {
                None
            },
            saving: pending.is_some(),
            offered: state.offered,
            thread: Some(tab.info.id.clone()),
            usable: tab.ready()
                && self.can_use(&tab.info.driver)
                && !self.conversation.disconnected,
        })
    }

    /// The catalogue a harness tab shows here: the dock's own by the
    /// engine's rule, every other tab its harness's report or the demo.
    pub(in crate::view) fn tab_catalogue(
        &self,
        tab: HarnessTab,
        place: Option<&DockModels>,
    ) -> Option<&HarnessCatalogue> {
        let key = match place {
            Some(place) if place.own == tab => place.key,
            _ => tab.catalogue(),
        };
        self.catalogues.get(&key)
    }

    /// The model a tab checks and the level it asks for: the dock's choice
    /// on its own tab, nothing on the others.
    pub(in crate::view) fn tab_wants<'a>(
        &self,
        tab: HarnessTab,
        place: Option<&'a DockModels>,
        catalogue: &'a HarnessCatalogue,
    ) -> (Option<&'a str>, Option<&'a str>) {
        match place.filter(|place| place.own == tab) {
            Some(place) => (
                models::chosen(
                    catalogue,
                    place.choice.model.as_deref(),
                    place.reported_model.as_deref(),
                ),
                place
                    .choice
                    .reasoning_level
                    .as_deref()
                    .or(place.reported_level.as_deref()),
            ),
            None => (None, None),
        }
    }

    /// Whether a pick on `tab` can take effect where the dock is.
    fn tab_usable(&self, tab: HarnessTab, place: Option<&DockModels>) -> bool {
        match place {
            Some(place) if place.thread.is_some() => place.own == tab && place.usable,
            _ => match tab.driver() {
                None => true,
                Some(driver) => {
                    self.harnesses_enabled
                        && self
                            .discovery
                            .choices()
                            .any(|choice| choice.driver == driver && choice.status.ready())
                }
            },
        }
    }

    pub(in crate::view) fn harness_rows(&self) -> Vec<Row> {
        let place = self.dock_models();
        match self.shelf_tab() {
            ShelfTab::Pinned => self.pinned_rows(place.as_ref()),
            ShelfTab::Harness(tab) => {
                let mut rows = match self.tab_catalogue(tab, place.as_ref()) {
                    Some(catalogue) => {
                        let (chosen, _) = self.tab_wants(tab, place.as_ref(), catalogue);
                        let source = Source {
                            tab,
                            catalogue,
                            enabled: self.tab_usable(tab, place.as_ref()),
                        };
                        models::rows(source, chosen, self.pins(), &self.dock.filter_text)
                            .into_iter()
                            .map(|row| model_row(row, false))
                            .collect()
                    }
                    None => self.default_rows(tab, place.as_ref()),
                };
                if tab == HarnessTab::Demos && self.new_thread.draft.is_some() {
                    rows.extend(self.script_rows());
                }
                rows
            }
        }
    }

    fn pins(&self) -> &models::Pins {
        &self.shell.preferences.value.pinned_models
    }

    fn pinned_rows(&self, place: Option<&DockModels>) -> Vec<Row> {
        let sources: Vec<_> = HarnessTab::ALL
            .into_iter()
            .filter_map(|tab| {
                Some(Source {
                    tab,
                    catalogue: self.tab_catalogue(tab, place)?,
                    enabled: self.tab_usable(tab, place),
                })
            })
            .collect();
        let chosen = place.and_then(|place| {
            let catalogue = self.tab_catalogue(place.own, Some(place))?;
            let (model, _) = self.tab_wants(place.own, Some(place), catalogue);
            Some((place.own, model?))
        });
        models::pinned(&sources, chosen, self.pins(), &self.dock.filter_text)
            .into_iter()
            .map(|row| model_row(row, true))
            .collect()
    }

    /// A harness that has reported no models: the harness default, as one
    /// row. In an open thread it names the thread's model.
    fn default_rows(&self, tab: HarnessTab, place: Option<&DockModels>) -> Vec<Row> {
        if let Some(place) = place.filter(|place| place.thread.is_some()) {
            if place.own != tab {
                return Vec::new();
            }
            let model = self
                .active_index()
                .and_then(|index| self.thread_model(&self.tabs[index]));
            return vec![Row {
                selected: true,
                enabled: false,
                ..Row::plain(
                    "thread-model-row",
                    model.unwrap_or_else(|| "Chosen by the harness".into()),
                    "This thread’s model",
                    Pick::Nothing,
                )
            }];
        }
        let Some(driver) = tab.driver() else {
            return Vec::new();
        };
        let label = discovery::label(&driver);
        let status = self
            .discovery
            .choices()
            .find(|choice| choice.driver == driver)
            .map(|choice| choice.status);
        let ready = status.as_ref().is_some_and(Availability::ready);
        let detail = status.as_ref().map_or_else(
            || {
                self.discovery
                    .message()
                    .unwrap_or_else(|| discovery::REAL_HARNESSES_OFF.into())
            },
            |status| status.issue().unwrap_or("Signed in").into(),
        );
        vec![Row {
            selected: ready && self.dock_driver().as_ref() == Some(&driver),
            enabled: ready,
            caution: !ready,
            ..Row::plain(label, "Harness default model", detail, Pick::Driver(driver))
        }]
    }

    /// The prepared scripts, on the New Thread screen's Demos tab: each
    /// plays a different conversation on the demo models.
    fn script_rows(&self) -> Vec<Row> {
        let chosen = self.dock_driver();
        Script::CATALOGUE
            .iter()
            .filter(|(script, label)| models::matches(&self.dock.filter_text, label, script))
            .enumerate()
            .map(|(index, &(script, label))| {
                let driver = DriverSpec::Scripted {
                    script: script.into(),
                };
                Row {
                    selected: chosen.as_ref() == Some(&driver),
                    section: (index == 0).then_some("Scripts"),
                    ..Row::plain(
                        format!("demo-{script}"),
                        label,
                        "Script",
                        Pick::Driver(driver),
                    )
                }
            })
            .collect()
    }

    /// The reasoning column: the levels of the highlighted model, else of
    /// the chosen one.
    pub(in crate::view) fn harness_meter(&self, rows: &[Row]) -> MeterView {
        let place = self.dock_models();
        let highlighted =
            self.dock
                .row
                .and_then(|index| rows.get(index))
                .and_then(|row| match &row.pick {
                    Pick::Model(tab, id) => Some((*tab, id.clone())),
                    _ => None,
                });
        let tab = highlighted.as_ref().map_or_else(
            || match self.shelf_tab() {
                ShelfTab::Harness(tab) => tab,
                ShelfTab::Pinned => place.as_ref().map_or(HarnessTab::Demos, |place| place.own),
            },
            |(tab, _)| *tab,
        );
        let catalogue = self.tab_catalogue(tab, place.as_ref());
        let (chosen, wanted) = catalogue.map_or((None, None), |catalogue| {
            self.tab_wants(tab, place.as_ref(), catalogue)
        });
        let model = highlighted
            .map(|(_, id)| id)
            .or_else(|| chosen.map(str::to_owned));
        MeterView {
            tab,
            meter: meter::meter(catalogue, model.as_deref(), wanted),
            model,
        }
    }
}

fn model_row(row: ModelRow, pinned_tab: bool) -> Row {
    let detail = match (pinned_tab, row.tag) {
        (true, Some(tag)) => format!("{} · {tag}", row.tab.label()),
        (true, None) => row.tab.label().to_owned(),
        (false, tag) => tag.unwrap_or_default(),
    };
    Row {
        selected: row.chosen,
        enabled: row.enabled,
        pin: Some(row.pinned),
        ..Row::plain(
            format!("model-{}-{}", row.tab.key(), row.id),
            row.label,
            detail,
            Pick::Model(row.tab, row.id),
        )
    }
}

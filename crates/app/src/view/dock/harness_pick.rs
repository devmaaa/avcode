//! Picks on the harness shelf: a model, a reasoning level or a pin. On the
//! New Thread screen a pick edits the draft; in an open thread it sends the
//! engine the thread's new choice, which takes effect with the next turn.

use avcode_events::{Command, DriverSpec, ModelChoice, RequestId, ThreadId};
use gpui_kit::*;

use super::super::WorkspaceView;
use crate::composer::dock::choice;
use crate::composer::dock::harness_tab::HarnessTab;
use crate::composer::dock::meter::Meter;
use crate::new_thread::Edit;
use crate::preferences;

const SAVING: &str = "Saving the model choice. Send again in a moment.";

pub(in crate::view) struct PendingPick {
    pub(in crate::view) choice: ModelChoice,
    request: RequestId,
}

impl WorkspaceView {
    pub(in crate::view) fn finish_model_pick(
        &mut self,
        thread: &ThreadId,
        request: RequestId,
    ) -> bool {
        if !self
            .dock
            .model_picks
            .get(thread)
            .is_some_and(|pick| pick.request == request)
        {
            return false;
        }
        self.dock.model_picks.remove(thread);
        if let Some(index) = self.tab_index(thread)
            && self.tabs[index].notice.as_deref() == Some(SAVING)
        {
            self.tabs[index].notice = None;
        }
        true
    }

    pub(in crate::view) fn model_pick_waiting(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = &mut self.tabs[index];
        if !self.dock.model_picks.contains_key(&tab.info.id) {
            return false;
        }
        tab.notice = Some(SAVING.into());
        cx.notify();
        true
    }

    /// Choose a model of `tab`'s catalogue, keeping the level asked for
    /// when the model takes it.
    pub(in crate::view) fn pick_model(
        &mut self,
        tab: HarnessTab,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let place = self.dock_models();
        let Some(catalogue) = self.tab_catalogue(tab, place.as_ref()) else {
            return;
        };
        let wanted = match place.as_ref().filter(|place| place.own == tab) {
            Some(_) => self.tab_wants(tab, place.as_ref(), catalogue).1,
            None => None,
        };
        let picked = choice::pick_model(catalogue, id, wanted);
        self.send_choice(tab, picked, cx);
    }

    /// Choose a level on the meter, for the model it shows.
    pub(crate) fn pick_level(&mut self, level: &str, cx: &mut Context<Self>) {
        let rows = self.harness_rows();
        let shown = self.harness_meter(&rows);
        let Meter::Levels(levels) = &shown.meter else {
            return;
        };
        if !levels.iter().any(|row| row.id == level) {
            return;
        }
        let place = self.dock_models();
        let (current, chosen) = match place.as_ref().filter(|place| place.own == shown.tab) {
            Some(place) => {
                let chosen = self
                    .tab_catalogue(shown.tab, Some(place))
                    .and_then(|catalogue| self.tab_wants(shown.tab, Some(place), catalogue).0)
                    .map(str::to_owned);
                (place.choice.clone(), chosen)
            }
            None => (ModelChoice::default(), None),
        };
        let picked = choice::pick_level(&current, shown.model.as_deref(), chosen.as_deref(), level);
        self.send_choice(shown.tab, picked, cx);
    }

    /// Move the chosen level one step, for the keyboard.
    pub(in crate::view) fn step_level(&mut self, higher: bool, cx: &mut Context<Self>) {
        let rows = self.harness_rows();
        let shown = self.harness_meter(&rows);
        if let Some(level) = crate::composer::dock::meter::beside(&shown.meter, higher) {
            let level = level.id.clone();
            self.pick_level(&level, cx);
        }
    }

    pub(crate) fn toggle_pin(
        &mut self,
        tab: HarnessTab,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_preference(
            preferences::Change::TogglePin(tab.key().to_owned(), id.to_owned()),
            window,
            cx,
        );
    }

    /// Where a pick goes: into the draft with its harness, or to the engine
    /// for the open thread when the pick is on the thread's own harness.
    fn send_choice(&mut self, tab: HarnessTab, picked: ModelChoice, cx: &mut Context<Self>) {
        let Some(place) = self.dock_models() else {
            if let Some(driver) = self.driver_for(tab) {
                self.change_draft(Edit::Model(driver, picked), cx);
            }
            return;
        };
        match place.thread {
            None => {
                if let Some(driver) = self.driver_for(tab) {
                    self.change_draft(Edit::Model(driver, picked), cx);
                }
            }
            Some(thread) if place.own == tab && place.usable => {
                if place.choice != picked {
                    let request = self.request_id();
                    self.dock.model_picks.insert(
                        thread.clone(),
                        PendingPick {
                            choice: picked.clone(),
                            request,
                        },
                    );
                    self.send_command(Command::SetModelChoice {
                        thread,
                        choice: picked,
                        request: Some(request),
                    });
                }
            }
            Some(_) => {}
        }
        cx.notify();
    }

    /// The harness a pick on `tab` starts the new thread on: the tab's
    /// harness, or for the demos the script already chosen.
    fn driver_for(&self, tab: HarnessTab) -> Option<DriverSpec> {
        if let Some(driver) = tab.driver() {
            return Some(driver);
        }
        Some(match self.dock_driver() {
            Some(driver @ DriverSpec::Scripted { .. }) => driver,
            _ => DriverSpec::Scripted {
                script: "markdown-tour".into(),
            },
        })
    }
}

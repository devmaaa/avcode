//! The open shelf assembled for drawing, and the harness shelf's tabs,
//! meter, notice and footer from the window's state.

use gpui_kit::*;

use super::super::WorkspaceView;
use super::harness::DockModels;
use crate::composer::dock::bar;
use crate::composer::dock::choice;
use crate::composer::dock::harness_tab::{HarnessTab, ShelfTab};
use crate::composer::dock::shelf::{Row, Shelf};
use crate::composer::shelf_view::{self, HarnessShelf, Notice, ShelfFooter, ShelfView, TabState};
use crate::discovery;
use crate::theme::tokens::StateKind;

impl WorkspaceView {
    /// The open shelf as drawn.
    pub(in crate::view) fn shelf(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let open = self.shown_shelf()?;
        let rows = self.shelf_rows(open);
        let main = window.viewport_size().width - self.visible_sidebar_width(window);
        let dock = f32::from(crate::theme::scale::deck::dock_width(main));
        let harness = (open == Shelf::Harness).then(|| self.harness_shelf(&rows, dock, window, cx));
        Some(shelf_view::render(
            ShelfView {
                shelf: open,
                rows: &rows,
                highlighted: self.dock.row,
                scroll: &self.dock.scroll,
                agents: (open == Shelf::Agents)
                    .then(|| (self.agent_shelf_count(), self.dock.agent_scroll.clone())),
                focus: &self.dock.focus,
                harness,
            },
            window,
            cx,
        ))
    }

    /// The harness shelf's parts around its rows.
    fn harness_shelf(&self, rows: &[Row], dock: f32, window: &Window, cx: &App) -> HarnessShelf {
        let place = self.dock_models();
        let shown = self.harness_meter(rows);
        let fold = bar::fold(dock);
        let filter = self.dock.filter.as_ref().filter(|filter| {
            fold.reasoning
                || !self.dock.filter_text.is_empty()
                || filter.input.read(cx).focus_handle(cx).is_focused(window)
        });
        HarnessShelf {
            tab: self.shelf_tab(),
            tabs: self.shelf_tabs(place.as_ref()),
            filter: filter.map(|filter| filter.input.clone()),
            meter_enabled: match &place {
                Some(place) if place.thread.is_some() => place.own == shown.tab && place.usable,
                _ => true,
            },
            meter: shown.meter,
            reasoning_scroll: self.dock.reasoning_scroll.clone(),
            empty: self.empty_list(place.as_ref()).into(),
            notice: place.as_ref().and_then(|place| self.choice_notice(place)),
            footer: self.shelf_footer(shown.tab),
            column: px(bar::reasoning_column(
                dock - f32::from(crate::theme::scale::deck::INSET * 2.),
            )),
            roomy: fold.reasoning,
            keys: fold.send,
        }
    }

    fn shelf_tabs(&self, place: Option<&DockModels>) -> Vec<TabState> {
        let in_thread = place.is_some_and(|place| place.thread.is_some());
        ShelfTab::ALL
            .into_iter()
            .map(|tab| match tab {
                ShelfTab::Pinned => TabState {
                    tab,
                    enabled: true,
                    warn: false,
                },
                ShelfTab::Harness(harness) => TabState {
                    tab,
                    enabled: !in_thread || place.is_some_and(|place| place.own == harness),
                    warn: self
                        .harness_status(harness)
                        .is_some_and(|status| !status.status.ready()),
                },
            })
            .collect()
    }

    fn harness_status(&self, tab: HarnessTab) -> Option<discovery::HarnessChoice<'_>> {
        tab.driver().and_then(|driver| {
            self.discovery
                .choices()
                .find(|choice| choice.driver == driver)
        })
    }

    /// What an empty list says: no match for the filter, nothing pinned, or
    /// a harness a thread cannot switch to.
    fn empty_list(&self, place: Option<&DockModels>) -> String {
        let filter = self.dock.filter_text.trim();
        if !filter.is_empty() {
            return format!("No model matches “{filter}”. Esc clears the filter.");
        }
        match self.shelf_tab() {
            ShelfTab::Pinned => "No pinned models yet. Pin one with its star or ⌘D.".into(),
            ShelfTab::Harness(tab)
                if place.is_some_and(|place| place.thread.is_some() && place.own != tab) =>
            {
                "A thread keeps the harness it started with.".into()
            }
            ShelfTab::Harness(_) => "This harness has reported no models.".into(),
        }
    }

    /// In an open thread: the harness's refusal of a chosen value, else a
    /// choice not yet confirmed.
    fn choice_notice(&self, place: &DockModels) -> Option<Notice> {
        let note = self.model_note(place)?;
        Some(Notice {
            text: note.0.into(),
            refusal: note.1,
        })
    }

    /// The note for the dock's thread, and whether it tells of a refusal.
    pub(in crate::view) fn model_note(&self, place: &DockModels) -> Option<(String, bool)> {
        place.thread.as_ref()?;
        if place.saving {
            return Some(("Saving the model choice…".into(), false));
        }
        let catalogue = self.tab_catalogue(place.own, Some(place));
        let harness = self
            .dock_driver()
            .map_or("The harness", |driver| discovery::label(&driver));
        if let Some(refusal) = &place.refusal {
            let refused = avcode_events::ModelChoice {
                model: refusal.model.clone(),
                reasoning_level: refusal.reasoning_level.clone(),
            };
            return Some((
                choice::refusal_note(harness, catalogue, &refused, refusal.reason),
                true,
            ));
        }
        if self.catalogues.stale(&place.own.catalogue()) && !place.choice.is_harness_default() {
            return Some((
                "Saved model choice may be stale. The harness will confirm it when it next runs."
                    .into(),
                false,
            ));
        }
        let pending = choice::unconfirmed(
            &place.choice,
            (
                place.reported_model.as_deref(),
                place.reported_level.as_deref(),
            ),
            (None, None),
        );
        choice::unconfirmed_note(catalogue, &pending, place.offered).map(|note| (note, false))
    }

    /// The footer names the harness whose levels the meter shows.
    fn shelf_footer(&self, tab: HarnessTab) -> ShelfFooter {
        let status = self.harness_status(tab);
        let (mut text, state) = match (tab.driver(), &status) {
            (None, _) => (
                "Plays a prepared script. No harness runs.".into(),
                StateKind::Neutral,
            ),
            (Some(_), Some(status)) => (
                status.status_detail(),
                if status.status.ready() {
                    StateKind::Success
                } else {
                    StateKind::Attention
                },
            ),
            (Some(_), None) => (
                self.discovery
                    .message()
                    .unwrap_or_else(|| discovery::REAL_HARNESSES_OFF.into()),
                StateKind::Neutral,
            ),
        };
        if self.catalogues.stale(&tab.catalogue()) {
            text.push_str(" · Saved model choices may be stale.");
        }
        ShelfFooter {
            name: tab
                .driver()
                .map_or("Demos", |driver| discovery::label(&driver))
                .into(),
            provider: tab.provider(),
            search_order_note: status
                .as_ref()
                .and_then(|choice| choice.search_order_note())
                .map(Into::into),
            version: status.and_then(|choice| choice.version()).map(Into::into),
            status: text.into(),
            state,
            help: (state == StateKind::Attention)
                .then(|| {
                    tab.driver()
                        .and_then(|driver| discovery::instructions(&driver))
                })
                .flatten(),
        }
    }
}

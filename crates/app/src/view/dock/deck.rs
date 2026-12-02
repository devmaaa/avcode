//! What the Decision Deck measured of itself when it was last drawn, and
//! the keys that reach it. The thread's area, the front card's bounds and
//! the dock's height are read back from layout, a frame late; a front card
//! that moved or changed height restarts its settling time, so nothing
//! that allows lands under a pointer that was aiming elsewhere.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

use super::super::WorkspaceView;
use crate::composer::deck::{self, AnswerKey, Card};
use crate::permission::allow_rule::SETTLING_TIME;
use crate::thread::questions::DecisionId;
use avcode_events::ThreadId;

use crate::thread_tab::ThreadTab;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::view) struct Surface {
    thread: ThreadId,
    native: Option<String>,
}

impl Surface {
    pub(in crate::view) fn of(tab: &ThreadTab) -> Self {
        Self {
            thread: tab.info.id.clone(),
            native: tab.native.as_ref().map(|open| open.id.clone()),
        }
    }
}

/// A front card by its thread.
type FrontCard = (ThreadId, Card);

#[derive(Default)]
struct Inner {
    surface: RefCell<Option<Surface>>,
    area: Cell<Option<Bounds<Pixels>>>,
    #[cfg(feature = "snapshots")]
    area_for_check: Cell<Option<Bounds<Pixels>>>,
    dock: Cell<Option<Pixels>>,
    persistent_deck: Cell<Pixels>,
    dock_overlay: Cell<Pixels>,
    front: RefCell<Option<(FrontCard, Bounds<Pixels>)>>,
    /// When the front card last moved or changed height under the pointer.
    moved: Cell<Option<Instant>>,
    /// A move not yet turned into a fresh settling time.
    restart: Cell<bool>,
}

/// One handle to what the last frame measured, shared with the listeners
/// that record it during layout.
#[derive(Clone, Default)]
pub(in crate::view) struct Measured(Rc<Inner>);

impl Measured {
    pub(in crate::view) fn begin(&self, surface: Option<Surface>) -> bool {
        if *self.0.surface.borrow() == surface {
            return false;
        }
        self.0.surface.replace(surface);
        self.0.area.set(None);
        self.0.dock.set(None);
        self.0.persistent_deck.set(px(0.));
        self.0.dock_overlay.set(px(0.));
        self.clear_front();
        true
    }

    pub(in crate::view) fn matches(&self, tab: &ThreadTab) -> bool {
        self.0.surface.borrow().as_ref().is_some_and(|surface| {
            surface.thread == tab.info.id
                && surface.native.as_deref() == tab.native.as_ref().map(|open| open.id.as_str())
        })
    }

    /// The thread's area, where a card must lie wholly to count as shown.
    pub(in crate::view) fn area(&self) -> Option<Bounds<Pixels>> {
        self.0.area.get()
    }

    /// The drawn height of the composer and the lines under it.
    pub(in crate::view) fn dock(&self) -> Option<Pixels> {
        self.0.dock.get()
    }

    pub(in crate::view) fn persistent_deck(&self) -> Pixels {
        self.0.persistent_deck.get()
    }

    pub(in crate::view) fn record_overlay(&self, height: Pixels) {
        self.0.dock_overlay.set(height);
    }

    pub(in crate::view) fn uncovered(&self) -> Option<Pixels> {
        Some(self.area()?.size.height - self.covered()?)
    }

    pub(in crate::view) fn covered(&self) -> Option<Pixels> {
        Some(self.dock()? + self.0.dock_overlay.get())
    }

    pub(in crate::view) fn record_persistent_deck(&self, height: Pixels, window: &mut Window) {
        if self.0.persistent_deck.replace(height) != height {
            window.request_animation_frame();
        }
    }

    /// The decision of `thread` whose card the last frame drew wholly
    /// inside the area.
    pub(in crate::view) fn visible(&self, thread: &ThreadId) -> Option<DecisionId> {
        let area = self.area()?;
        #[cfg(feature = "snapshots")]
        let area = self.0.area_for_check.get().unwrap_or(area);
        match &*self.0.front.borrow() {
            Some(((drawn, Card::Decision(id)), bounds))
                if drawn == thread && deck::fit::inside(*bounds, area) =>
            {
                Some(id.clone())
            }
            _ => None,
        }
    }

    /// Whether the front card moved within its settling time before `now`.
    pub(in crate::view) fn settling(&self, now: Instant) -> bool {
        self.0
            .moved
            .get()
            .is_some_and(|moved| now.saturating_duration_since(moved) < SETTLING_TIME)
    }

    /// A move the view has not yet answered with a fresh settling time.
    pub(in crate::view) fn take_restart(&self) -> bool {
        self.0.restart.take()
    }

    /// Record the thread's area.
    pub(in crate::view) fn record_area(&self, area: Bounds<Pixels>, window: &mut Window) {
        if self.0.area.replace(Some(area)) != Some(area) {
            window.request_animation_frame();
        }
    }

    /// Record the dock's height.
    pub(in crate::view) fn record_dock(&self, height: Pixels, window: &mut Window) {
        if self.0.dock.replace(Some(height)) != Some(height) {
            window.request_animation_frame();
        }
    }

    /// Record the front card's bounds. The same card whose choices moved
    /// under the pointer starts its settling time again.
    pub(in crate::view) fn record_front(
        &self,
        card: &FrontCard,
        bounds: Bounds<Pixels>,
        now: Instant,
        window: &mut Window,
    ) {
        if self.update_front(card, bounds, now) {
            window.request_animation_frame();
        }
    }

    fn update_front(&self, card: &FrontCard, bounds: Bounds<Pixels>, now: Instant) -> bool {
        let previous = self.0.front.replace(Some((card.clone(), bounds)));
        match previous {
            Some((before, at)) if &before == card && at == bounds => return false,
            Some((before, at)) if &before == card && deck::fit::moved(at, bounds) => {
                self.0.moved.set(Some(now));
                self.0.restart.set(true);
            }
            _ => {}
        }
        true
    }

    /// Forget the front card: nothing is drawn in front.
    pub(in crate::view) fn clear_front(&self) {
        self.0.front.replace(None);
        self.0.moved.set(None);
        self.0.restart.set(false);
    }
}

impl WorkspaceView {
    /// ⌘1, ⌘2 and ⌘3 before the permission keys see them: a shelf in front
    /// takes them as its own, a tucked deck swallows them, and the front
    /// decision can refuse immediately and allow once it has settled.
    pub(in crate::view) fn deck_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let mods = key.modifiers;
        if !mods.platform || mods.shift || mods.alt || mods.control {
            return;
        }
        if !matches!(key.key.as_str(), "1" | "2" | "3") || self.new_thread.draft.is_some() {
            return;
        }
        let Some(index) = self.active_index() else {
            return;
        };
        let (front, tucked) = self.deck_front(&self.tabs[index]);
        match deck::answer_key(front.as_ref(), tucked) {
            AnswerKey::Front => {
                let now = cx.background_executor().now();
                let allowing = key.key != "3";
                if front.is_some()
                    && ((allowing && self.dock.measured.settling(now))
                        || self
                            .permissions
                            .thread
                            .value()
                            .is_none_or(|(key, since, resolved)| {
                                resolved
                                    || (allowing
                                        && now.saturating_duration_since(since) < SETTLING_TIME)
                                    || !self.decision_is_front(key)
                            }))
                {
                    cx.stop_propagation();
                }
            }
            AnswerKey::Shelf => {
                cx.stop_propagation();
                if !event.is_held {
                    self.shelf_key(key, window, cx);
                }
            }
            AnswerKey::Swallow => cx.stop_propagation(),
        }
    }
}

#[cfg(feature = "snapshots")]
impl WorkspaceView {
    /// Occlude the measured top edge without moving the painted controls.
    pub(crate) fn snapshot_clip_front(&self) -> bool {
        let measured = &self.dock.measured;
        let Some(area) = measured.area() else {
            return false;
        };
        let Some((_, front)) = measured.0.front.borrow().clone() else {
            return false;
        };
        measured.0.area_for_check.set(Some(Bounds::from_corners(
            point(area.left(), front.top() + px(1.)),
            area.bottom_right(),
        )));
        true
    }

    pub(crate) fn snapshot_measure_front_movement(&self, cx: &App) -> bool {
        let measured = &self.dock.measured;
        let Some((card, mut bounds)) = measured.0.front.borrow().clone() else {
            return false;
        };
        bounds.origin.x += px(1.);
        measured.update_front(&card, bounds, cx.background_executor().now())
    }

    /// The open thread's padding under its last line.
    pub(crate) fn snapshot_thread_padding(&self) -> Option<Pixels> {
        Some(self.thread_padding(&self.tabs[self.active_index()?]))
    }

    /// The dock's measured height.
    pub(crate) fn snapshot_dock_height(&self) -> Option<Pixels> {
        self.dock.measured.dock()
    }

    /// The open thread's front card and whether its deck is tucked.
    pub(crate) fn snapshot_deck_front(&self) -> (Option<Card>, bool) {
        self.active_index()
            .map_or((None, false), |index| self.deck_front(&self.tabs[index]))
    }
}

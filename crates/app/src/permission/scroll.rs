//! What an opened review's inner scroll box has exposed for its version.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use gpui_kit::{App, Bounds, Pixels, ScrollHandle, Window, px};

use super::allow_rule::SETTLING_TIME;
use super::version::Version;

/// Whether all text elements in this frame already hold the current input.
/// A literal view may initially lay out an empty, still-parsing document.
#[derive(Clone)]
pub(crate) struct ReviewPaint {
    parsed: Rc<Cell<bool>>,
    shortened: Rc<Cell<bool>>,
}

impl Default for ReviewPaint {
    fn default() -> Self {
        Self {
            parsed: Rc::new(Cell::new(true)),
            shortened: Rc::default(),
        }
    }
}

impl ReviewPaint {
    pub(crate) fn waiting_for_text(&self) {
        self.parsed.set(false);
    }

    pub(crate) fn ready(&self) -> bool {
        self.parsed.get()
    }

    pub(crate) fn cut_text(&self) {
        self.shortened.set(true);
    }

    pub(crate) fn shortened(&self) -> bool {
        self.shortened.get()
    }
}

#[derive(Default)]
pub(crate) struct ReviewScroll(RefCell<Option<(Version, OpenReview)>>);

#[derive(Clone, Default)]
pub(crate) struct OpenReview {
    pub(crate) handle: ScrollHandle,
    reading: Rc<Cell<Reading>>,
}

#[derive(Clone, Copy, Default)]
struct Reading {
    last: Option<View>,
    end: Option<Instant>,
    read: bool,
    exposure: Exposure,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct View {
    bounds: Bounds<Pixels>,
    extent: Pixels,
    offset: Pixels,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Exposure {
    pub(crate) shown: bool,
    pub(crate) shortened: bool,
    pub(crate) since: Option<Instant>,
}

impl ReviewScroll {
    pub(crate) fn open(&self, version: Option<Version>) -> OpenReview {
        let Some(version) = version else {
            return OpenReview::default();
        };
        let mut state = self.0.borrow_mut();
        if let Some((previous, review)) = state.as_ref()
            && *previous == version
        {
            return review.clone();
        }
        let review = OpenReview::default();
        *state = Some((version, review.clone()));
        review
    }

    pub(crate) fn hide(&self) {
        if let Some((_, open)) = &*self.0.borrow() {
            open.hide();
        }
    }
}

impl OpenReview {
    pub(crate) fn exposure(&self) -> Exposure {
        self.reading.get().exposure
    }

    fn hide(&self) {
        self.reading.set(Reading {
            read: self.reading.get().read,
            ..Reading::default()
        });
    }

    pub(crate) fn measure(
        &self,
        bounds: Bounds<Pixels>,
        paint: &ReviewPaint,
        window: &mut Window,
        cx: &App,
    ) -> bool {
        let max = self.handle.max_offset();
        let view = View {
            bounds,
            extent: max.y,
            offset: self.handle.offset().y,
        };
        let shortened = paint.shortened() || max.x > px(0.);
        let mut reading = self.reading.get();
        let before = reading.exposure;
        let moved = reading.observe(
            view,
            window.content_mask().bounds,
            paint.ready(),
            shortened,
            cx.background_executor().now(),
        );
        self.reading.set(reading);
        if before != reading.exposure || moved {
            window.request_animation_frame();
        }
        moved
    }
}

impl Reading {
    fn observe(
        &mut self,
        view: View,
        mask: Bounds<Pixels>,
        ready: bool,
        shortened: bool,
        now: Instant,
    ) -> bool {
        let before = self.exposure;
        let valid = ready && !shortened && crate::composer::deck::fit::inside(view.bounds, mask);
        let previous = std::mem::replace(&mut self.last, valid.then_some(view));
        let same_room =
            previous.is_some_and(|last| last.bounds == view.bounds && last.extent == view.extent);
        // A resize can clamp an offset to the end. Only a change of offset
        // inside the same scrolling viewport starts reading the end.
        if !(valid && same_room && view.extent > px(0.) && view.offset <= -view.extent) {
            self.end = None;
        } else if !self.read && previous.is_some_and(|last| last.offset != view.offset) {
            self.end = Some(now);
        }
        if self
            .end
            .is_some_and(|end| now.saturating_duration_since(end) >= SETTLING_TIME)
        {
            self.read = true;
            self.end = None;
        }
        let shown = valid && (view.extent == px(0.) || self.read || self.end.is_some());
        self.exposure = Exposure {
            shown,
            shortened,
            since: shown.then(|| {
                if same_room {
                    before.since.unwrap_or(now)
                } else {
                    now
                }
            }),
        };
        before.shown && self.exposure.shown && !same_room && !self.read
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opened_review_requires_the_end_and_resets_with_the_version() {
        let first = Version::of(&"first");
        let changed = Version::of(&"changed");
        let scroll = ReviewScroll::default();
        let initial = scroll.open(first);
        initial.reading.set(Reading {
            read: true,
            ..Reading::default()
        });
        assert!(scroll.open(first).reading.get().read);
        assert!(!scroll.open(changed).reading.get().read);
        assert!(!scroll.open(first).reading.get().read);
    }

    #[test]
    fn a_clipped_viewport_cannot_record_the_end() {
        let viewport = Bounds::new(
            gpui_kit::point(px(10.), px(0.)),
            gpui_kit::size(px(100.), px(100.)),
        );
        let mask = Bounds::new(
            gpui_kit::point(px(0.), px(0.)),
            gpui_kit::size(px(100.), px(100.)),
        );
        let mut reading = Reading::default();
        let now = Instant::now();
        let mut view = View {
            bounds: viewport,
            extent: px(200.),
            offset: px(0.),
        };
        reading.observe(view, mask, true, false, now);
        view.offset = px(-200.);
        reading.observe(view, mask, true, false, now);
        reading.observe(view, mask, true, false, now + SETTLING_TIME);
        assert!(!reading.exposure.shown);
        assert!(!reading.read);
    }

    #[test]
    fn scrolling_to_the_end_must_hold_there_before_it_stays_read() {
        let bounds = Bounds::new(
            gpui_kit::point(px(0.), px(0.)),
            gpui_kit::size(px(100.), px(100.)),
        );
        let mut reading = Reading::default();
        let now = Instant::now();
        let mut view = View {
            bounds,
            extent: px(200.),
            offset: px(0.),
        };
        reading.observe(view, bounds, true, false, now);
        view.offset = -view.extent;
        reading.observe(view, bounds, true, false, now);
        assert!(reading.exposure.shown);
        assert!(!reading.read);
        reading.observe(view, bounds, true, false, now + SETTLING_TIME);
        assert!(reading.read);
    }
}

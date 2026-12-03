//! What an opened review's inner scroll box has exposed for its version.

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::Instant,
};

use gpui_kit::{App, Bounds, FocusHandle, Font, Pixels, Point, ScrollHandle, Window, point, px};

use super::ReviewDetails;
use super::allow_rule::SETTLING_TIME;
use super::selection::{HitRows, Selection, Source};
use super::version::SourceVersion;

/// Whether any text element in this frame drew less than all of its part
/// of the input. The review rows lay out in the frame they are given, so
/// nothing waits for a parse.
#[derive(Clone, Default)]
pub(crate) struct ReviewPaint {
    shortened: Rc<Cell<bool>>,
    rows: Rc<RefCell<Vec<(RowLayout, HitRows)>>>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RowLayout {
    pub(crate) width: Pixels,
    pub(crate) font: Font,
    pub(crate) size: Pixels,
    pub(crate) line: Pixels,
    pub(crate) cell: Pixels,
    pub(crate) rows: usize,
}

impl ReviewPaint {
    pub(crate) fn cut_text(&self) {
        self.shortened.set(true);
    }

    pub(crate) fn shortened(&self) -> bool {
        self.shortened.get()
    }

    pub(crate) fn rows(&self, layout: RowLayout, hit: HitRows) {
        self.rows.borrow_mut().push((layout, hit));
    }

    pub(crate) fn offset_at(&self, position: Point<Pixels>) -> Option<usize> {
        self.rows
            .borrow()
            .iter()
            .map(|(_, hit)| hit)
            .filter(|hit| !hit.visible.is_empty())
            .min_by_key(|hit| hit.distance(position))
            .and_then(|hit| hit.offset(position))
    }

    fn shows_end(&self) -> bool {
        self.rows
            .borrow()
            .last()
            .is_none_or(|(_, hit)| hit.end_visible())
    }
}

#[derive(Default)]
pub(crate) struct ReviewScroll(RefCell<Option<(SourceVersion, OpenReview)>>);

#[derive(Clone, Default)]
pub(crate) struct OpenReview {
    pub(crate) handle: ScrollHandle,
    pub(crate) selection: Rc<RefCell<Selection>>,
    focus: Rc<OnceCell<FocusHandle>>,
    source: Rc<OnceCell<Rc<Source>>>,
    /// The review in its exact spelling (`permission::exact`), shown on
    /// request; the same bytes as `source`.
    exact: Rc<Cell<bool>>,
    exact_source: Rc<OnceCell<Rc<Source>>>,
    reading: Rc<Cell<Reading>>,
    layout: Rc<RefCell<Option<Layout>>>,
    rows: Rc<Cell<usize>>,
}

#[derive(PartialEq)]
struct Layout {
    width: Pixels,
    dark: bool,
    scale: f32,
    blocks: Vec<RowLayout>,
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
    pub(crate) fn open(&self, version: Option<SourceVersion>) -> OpenReview {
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
        self.selection.borrow_mut().pointer = None;
        self.reading.set(Reading {
            read: self.reading.get().read,
            ..Reading::default()
        });
    }

    pub(crate) fn source(&self, details: &ReviewDetails) -> Rc<Source> {
        let drawn = self
            .source
            .get_or_init(|| Rc::new(Source::new(details)))
            .clone();
        if self.exact.get() {
            return self
                .exact_source
                .get_or_init(|| Rc::new(Source::exact(details)))
                .clone();
        }
        drawn
    }

    /// Whether the review shows its exact spelling.
    pub(crate) fn exact(&self) -> bool {
        self.exact.get()
    }

    pub(crate) fn toggle_exact(&self) {
        self.exact.set(!self.exact.get());
    }

    pub(crate) fn focus(&self, cx: &App) -> FocusHandle {
        self.focus
            .get_or_init(|| cx.focus_handle().tab_stop(true).tab_index(0))
            .clone()
    }

    pub(crate) fn row_count(&self) -> usize {
        self.rows.get()
    }

    pub(crate) fn copy(&self, all: bool, window: &mut Window, cx: &mut App) -> bool {
        let Some(source) = self.source.get() else {
            return false;
        };
        let mut selection = self.selection.borrow_mut();
        let range = if all {
            0..source.len()
        } else {
            selection.range()
        };
        if range.is_empty() {
            return false;
        }
        selection.copy_limited = !source.copy(range, cx);
        window.refresh();
        true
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
        let layout = Layout {
            width: bounds.size.width,
            dark: crate::theme::tokens::Palette::of(cx).dark,
            scale: window.scale_factor(),
            blocks: paint
                .rows
                .borrow()
                .iter()
                .map(|(layout, _)| layout.clone())
                .collect(),
        };
        let count = layout.blocks.iter().map(|block| block.rows).sum();
        let new_count = self.rows.replace(count) != count;
        let previous = self.layout.replace(Some(layout));
        let changed = previous.is_some() && previous != *self.layout.borrow();
        let viewport_changed = reading
            .last
            .is_some_and(|last| last.bounds.size != bounds.size || last.extent != max.y);
        if changed {
            reading.invalidate_layout();
        }
        // Shrinking or growing the viewport vertically does not rewrap
        // text, but it can also clamp an unread review to the new end.
        let clamped = (changed || viewport_changed)
            && !reading.read
            && max.y > px(0.)
            && view.offset <= -max.y;
        if clamped {
            self.handle.set_offset(point(px(0.), px(0.)));
        }
        let moved = reading.observe(
            view,
            window.content_mask().bounds,
            shortened,
            paint.shows_end(),
            cx.background_executor().now(),
        );
        self.reading.set(reading);
        if before != reading.exposure || moved || changed || new_count || clamped {
            window.request_animation_frame();
        }
        self.drag(bounds, paint, window);
        moved
    }

    fn drag(&self, bounds: Bounds<Pixels>, paint: &ReviewPaint, window: &mut Window) {
        let mut selection = self.selection.borrow_mut();
        let Some(pointer) = selection.pointer else {
            return;
        };
        if let Some(offset) = paint.offset_at(pointer) {
            selection.head = offset;
        }
        let delta = if pointer.y < bounds.top() {
            bounds.top() - pointer.y
        } else if pointer.y > bounds.bottom() {
            bounds.bottom() - pointer.y
        } else {
            return;
        };
        let offset = self.handle.offset();
        let step = px(2.) + delta.abs().min(px(120.)) * 0.25;
        let y = (offset.y + if delta > px(0.) { step } else { -step })
            .clamp(-self.handle.max_offset().y, px(0.));
        if y != offset.y {
            self.handle.set_offset(point(offset.x, y));
            window.request_animation_frame();
        }
    }
}

impl Reading {
    fn invalidate_layout(&mut self) {
        self.read = false;
        self.last = None;
        self.end = None;
    }

    fn observe(
        &mut self,
        view: View,
        mask: Bounds<Pixels>,
        shortened: bool,
        end_visible: bool,
        now: Instant,
    ) -> bool {
        let before = self.exposure;
        let valid = !shortened && crate::composer::deck::fit::inside(view.bounds, mask);
        let previous = std::mem::replace(&mut self.last, valid.then_some(view));
        let same_room =
            previous.is_some_and(|last| last.bounds == view.bounds && last.extent == view.extent);
        // A resize can clamp an offset to the end. Only a change of offset
        // inside the same scrolling viewport starts reading the end.
        if !(valid
            && same_room
            && end_visible
            && view.extent > px(0.)
            && view.offset <= -view.extent)
        {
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
    use crate::permission::version::Version;

    #[test]
    fn an_opened_review_requires_the_end_and_resets_with_the_version() {
        let version = |text, read_back| {
            Version::of(&text).map(|request| SourceVersion { request, read_back })
        };
        let first = version("first", false);
        let read_back = version("first", true);
        let changed = version("changed", false);
        let scroll = ReviewScroll::default();
        let initial = scroll.open(first);
        initial.reading.set(Reading {
            read: true,
            ..Reading::default()
        });
        initial.selection.borrow_mut().head = 4;
        assert!(scroll.open(first).reading.get().read);
        assert_eq!(scroll.open(first).selection.borrow().range(), 0..4);
        assert!(!scroll.open(read_back).reading.get().read);
        assert!(scroll.open(read_back).selection.borrow().range().is_empty());
        let replacement = scroll.open(changed);
        assert!(!replacement.reading.get().read);
        assert!(replacement.selection.borrow().range().is_empty());
        assert!(!scroll.open(first).reading.get().read);
    }

    #[test]
    fn a_clipped_viewport_cannot_record_the_end() {
        let viewport = Bounds::new(point(px(10.), px(0.)), gpui_kit::size(px(100.), px(100.)));
        let mask = Bounds::new(point(px(0.), px(0.)), gpui_kit::size(px(100.), px(100.)));
        let mut reading = Reading::default();
        let now = Instant::now();
        let mut view = View {
            bounds: viewport,
            extent: px(200.),
            offset: px(0.),
        };
        reading.observe(view, mask, false, true, now);
        view.offset = px(-200.);
        reading.observe(view, mask, false, true, now);
        reading.observe(view, mask, false, true, now + SETTLING_TIME);
        assert!(!reading.exposure.shown);
        assert!(!reading.read);
    }

    #[test]
    fn scrolling_to_the_end_must_hold_there_before_it_stays_read() {
        let bounds = Bounds::new(point(px(0.), px(0.)), gpui_kit::size(px(100.), px(100.)));
        let mut reading = Reading::default();
        let now = Instant::now();
        let mut view = View {
            bounds,
            extent: px(200.),
            offset: px(0.),
        };
        reading.observe(view, bounds, false, true, now);
        view.offset = -view.extent;
        reading.observe(view, bounds, false, true, now);
        assert!(reading.exposure.shown);
        assert!(!reading.read);
        reading.observe(view, bounds, false, true, now + SETTLING_TIME);
        assert!(reading.read);
    }
}

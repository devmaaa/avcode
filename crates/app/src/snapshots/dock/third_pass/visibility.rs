//! Exercise an inner review in an otherwise visible card, with and without
//! a clipping ancestor. The scroll extent comes from the drawn content.

use gpui_kit::component::ThemeMode;
use gpui_kit::*;

use crate::permission::allow_rule::SETTLING_TIME;
use crate::permission::scroll::{OpenReview, ReviewPaint};
use crate::snapshots::{Fixture, Result};

pub(super) fn clipped() -> Result<()> {
    let mut view = Probe::new(true)?;
    view.scroll_to_end()?;
    view.fixture.cx.advance_clock(SETTLING_TIME);
    view.draw()?;
    if view.review.exposure().shown {
        return Err("a review clipped by its ancestor recorded the end".into());
    }
    Ok(())
}

pub(super) fn hold() -> Result<()> {
    let mut view = Probe::new(false)?;
    view.scroll_to_end()?;
    view.scroll_to_start()?;
    view.fixture.cx.advance_clock(SETTLING_TIME);
    view.draw()?;
    if view.review.exposure().shown {
        return Err("a visit to the end was remembered without settling".into());
    }
    view.scroll_to_end()?;
    view.fixture.cx.advance_clock(SETTLING_TIME);
    view.draw()?;
    view.scroll_to_start()?;
    if !view.review.exposure().shown {
        return Err("the settled end was forgotten on scrolling back".into());
    }
    Ok(())
}

struct Probe {
    fixture: Fixture,
    window: WindowHandle<ReviewCard>,
    review: OpenReview,
}

impl Probe {
    fn new(clipped: bool) -> Result<Self> {
        let mut fixture = Fixture::with_config(
            avcode_engine::EngineConfig::default(),
            size(px(670.), px(440.)),
            ThemeMode::Light,
        )?;
        let review = OpenReview::default();
        let target = review.clone();
        let window = fixture
            .cx
            .open_window(size(px(300.), px(200.)), move |_, cx| {
                cx.new(|_| ReviewCard { target, clipped })
            })?;
        let mut probe = Self {
            fixture,
            window,
            review,
        };
        probe.draw()?;
        Ok(probe)
    }

    fn draw(&mut self) -> Result<()> {
        self.fixture.cx.run_until_parked();
        Ok(self
            .fixture
            .cx
            .update_window(self.window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            })?)
    }

    fn scroll_to_end(&mut self) -> Result<()> {
        let extent = self.review.handle.max_offset().y;
        if extent <= px(0.) {
            return Err("the probe's review had no scroll extent".into());
        }
        self.review.handle.set_offset(point(px(0.), -extent));
        self.draw()?;
        if self.review.handle.offset().y != -extent {
            return Err("the probe's viewport did not reach the end".into());
        }
        Ok(())
    }

    fn scroll_to_start(&mut self) -> Result<()> {
        self.review.handle.set_offset(point(px(0.), px(0.)));
        self.draw()
    }
}

struct ReviewCard {
    target: OpenReview,
    clipped: bool,
}

impl Render for ReviewCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let review = self.target.clone();
        let handle = review.handle.clone();
        div().size_full().p(px(12.)).child(
            div()
                .w(px(if self.clipped { 140. } else { 180. }))
                .h(px(100.))
                .overflow_hidden()
                .child(
                    div()
                        .w(px(180.))
                        .on_children_prepainted(move |children, window, cx| {
                            if let Some(&viewport) = children.first() {
                                review.measure(viewport, &ReviewPaint::default(), window, cx);
                            }
                        })
                        .child(
                            div()
                                .id("probe-review")
                                .w_full()
                                .h(px(100.))
                                .overflow_y_scroll()
                                .track_scroll(&handle)
                                .child(div().h(px(500.))),
                        ),
                ),
        )
    }
}

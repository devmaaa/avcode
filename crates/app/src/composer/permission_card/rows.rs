//! The review text drawn by rows in a window: the text is cut into rows at
//! the well's width once (`permission::rows`), the element is as tall as
//! all of them, and each frame shapes and paints only the rows inside the
//! visible part of the scroll box and a margin around it. A line of any
//! length wraps and is windowed the same way, so a request of the engine's
//! largest size opens and scrolls in one frame, and the scroll box's end
//! is still the end of the text.

use std::cell::RefCell;
use std::ops::Range;
use std::panic::Location;
use std::rc::Rc;

use gpui_kit::*;

use crate::permission::rows;
use crate::permission::scroll::ReviewPaint;

/// Rows shaped above and below the visible ones, so a scroll step of a
/// few lines lands on rows already laid out in this frame's terms.
const MARGIN: usize = 8;

#[derive(IntoElement)]
pub(super) struct Review {
    pub(super) id: &'static str,
    pub(super) text: SharedString,
    pub(super) line_height: Pixels,
    pub(super) paint: ReviewPaint,
}

impl RenderOnce for Review {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let cache = window
            .use_keyed_state(self.id, cx, |_, _| Rc::new(RefCell::new(Cut::default())))
            .read(cx)
            .clone();
        Rows {
            text: self.text,
            line_height: self.line_height,
            paint: self.paint,
            cut: cache,
        }
    }
}

/// Widths kept per text: layout can measure at more than one width in a
/// frame, and each must not cut the text again.
const WIDTHS: usize = 4;

/// A width, a face and a size the text is cut at.
type Measure = (Pixels, Font, Pixels);

/// The rows of one text at the last few widths and faces, kept between
/// frames.
#[derive(Default)]
struct Cut {
    text: SharedString,
    cuts: Vec<(Measure, Rc<Vec<Range<usize>>>)>,
}

impl Cut {
    fn rows(
        &mut self,
        text: &SharedString,
        (width, font, size): (Pixels, &Font, Pixels),
        window: &Window,
    ) -> Rc<Vec<Range<usize>>> {
        if self.text != *text {
            self.text = text.clone();
            self.cuts.clear();
        }
        let key = (width, font.clone(), size);
        if let Some((_, rows)) = self.cuts.iter().find(|(cut, _)| *cut == key) {
            return rows.clone();
        }
        let system = window.text_system();
        let id = Some(system.resolve_font(font));
        let mut measured = std::collections::HashMap::new();
        let mut advance = |character: char| {
            *measured.entry(character).or_insert_with(|| {
                id.and_then(|id| system.advance(id, size, character).ok())
                    // A character the face lacks comes from a fallback face:
                    // count it wide so its row can never overflow.
                    .map_or(f32::from(size) * 2., |advance| f32::from(advance.width))
            })
        };
        let first = advance(' ');
        let uniform = (' '..='~')
            .all(|character| advance(character) == first)
            .then_some(first);
        let rows = Rc::new(rows::wrap(text, f32::from(width), uniform, &mut advance));
        if self.cuts.len() == WIDTHS {
            self.cuts.remove(0);
        }
        self.cuts.push((key, rows.clone()));
        rows
    }
}

struct Rows {
    text: SharedString,
    line_height: Pixels,
    paint: ReviewPaint,
    cut: Rc<RefCell<Cut>>,
}

impl Element for Rows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<(Point<Pixels>, ShapedLine)>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let face = face(window);
        let text = self.text.clone();
        let cut = self.cut.clone();
        let line_height = self.line_height;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            // Asked for its own width, the review claims none: it takes
            // the width it is given and wraps to it.
            let Some(width) = width else {
                return size(Pixels::ZERO, line_height);
            };
            let rows = cut
                .borrow_mut()
                .rows(&text, (width, &face.0, face.1), window);
            size(width, line_height * rows.len() as f32)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let (font, size) = face(window);
        let rows = self
            .cut
            .borrow_mut()
            .rows(&self.text, (bounds.size.width, &font, size), window);
        let visible = bounds.intersect(&window.content_mask().bounds);
        if visible.size.height <= Pixels::ZERO || self.line_height <= Pixels::ZERO {
            return Vec::new();
        }
        let first = ((visible.top() - bounds.top()) / self.line_height).floor() as usize;
        let last = ((visible.bottom() - bounds.top()) / self.line_height).ceil() as usize;
        let color = window.text_style().color;
        let window_rows = rows::window(first, last, MARGIN, rows.len());
        #[cfg(feature = "snapshots")]
        SHAPED.with(|most| most.set(most.get().max(window_rows.len())));
        let mut shaped = Vec::new();
        for index in window_rows {
            // A space the row breaks after may hang past the edge; it
            // draws nothing, so it is not shaped.
            let row = self.text[rows[index].clone()].trim_end_matches(' ');
            let text = SharedString::from(row.to_owned());
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(text, size, &[run], None);
            if line.width() > bounds.size.width + px(0.5) {
                // A row the model measured too narrow would be cut at the
                // edge; the request then cannot count as shown.
                self.paint.cut_text();
            }
            let origin = point(
                bounds.left(),
                bounds.top() + self.line_height * index as f32,
            );
            shaped.push((origin, line));
        }
        shaped
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        shaped: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (origin, line) in shaped.iter() {
            let _ = line.paint(*origin, self.line_height, TextAlign::Left, None, window, cx);
        }
    }
}

/// The face and size the surrounding text style sets.
fn face(window: &Window) -> (Font, Pixels) {
    let style = window.text_style();
    (style.font(), style.font_size.to_pixels(window.rem_size()))
}

#[cfg(feature = "snapshots")]
thread_local! {
    static SHAPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The most review rows one layout pass shaped since the last call, for
/// the off-screen checks that keep a pass's work to the rows on screen.
/// (GPUI may lay a card out more than once in a frame; shaping a row again
/// in the same frame is answered from its line layout cache.)
#[cfg(feature = "snapshots")]
pub(crate) fn take_shaped() -> usize {
    SHAPED.with(|shaped| shaped.replace(0))
}

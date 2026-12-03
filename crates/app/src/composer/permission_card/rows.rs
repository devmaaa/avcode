//! The permission review keeps its full row plan and draws only the rows
//! in the viewport and its immediate margin.

use std::{cell::RefCell, ops::Range, panic::Location, rc::Rc};

use gpui_kit::*;

use crate::permission::rows::{self, Kind, Piece};
use crate::permission::scroll::{OpenReview, ReviewPaint, RowLayout};
use crate::permission::selection::{HitRows, Section};

mod alphabet;
mod glyphs;
mod pointer;

use alphabet::Alphabet;
use glyphs::Glyphs;
pub(crate) use glyphs::ReviewFontSystem;

const MARGIN: usize = 8;
const WIDTHS: usize = 4;

#[derive(IntoElement)]
pub(super) struct Review {
    pub(super) id: &'static str,
    pub(super) section: Section,
    pub(super) line_height: Pixels,
    pub(super) paint: ReviewPaint,
    pub(super) scroll: OpenReview,
    pub(super) selection_color: Rgba,
}

impl RenderOnce for Review {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let cache = window
            .use_keyed_state(self.id, cx, |_, _| Rc::new(RefCell::new(Cut::default())))
            .read(cx)
            .clone();
        Rows {
            review: self,
            cut: cache,
        }
    }
}

type Face = (Font, Pixels, u32, Pixels);

#[derive(Default)]
struct Cut {
    text: SharedString,
    face: Option<Face>,
    font: Option<Rc<ReviewFont>>,
    plan: Option<Rc<rows::Text>>,
    /// The section's own plan the cut was made from: a new one (the exact
    /// spelling turned on or off) re-plans.
    base: Option<Rc<rows::Text>>,
    widths: Vec<(usize, Rc<Vec<rows::Row>>)>,
}

struct ReviewFont {
    alphabet: Alphabet,
    glyphs: Glyphs,
}

struct CutRows {
    font: Rc<ReviewFont>,
    plan: Rc<rows::Text>,
    rows: Rc<Vec<rows::Row>>,
}

impl Cut {
    fn plan(
        &mut self,
        section: &Section,
        width: Pixels,
        face: &Face,
        window: &Window,
        cx: &App,
    ) -> Option<CutRows> {
        let face_changed = self.face.as_ref() != Some(face);
        if face_changed {
            self.face = Some(face.clone());
            self.font = ReviewFont::new(face, window, cx).map(Rc::new);
        }
        let font = self.font.as_ref()?.clone();
        let new_plan = !self
            .base
            .as_ref()
            .is_some_and(|base| Rc::ptr_eq(base, &section.plan));
        if face_changed || self.plan.is_none() || self.text != section.text || new_plan {
            self.text = section.text.clone();
            self.base = Some(section.plan.clone());
            self.plan = Some(
                section
                    .plan
                    .with_fallback(&section.text, |piece| {
                        font.glyphs.get(&piece.display(), piece.cells).is_some()
                    })
                    .map_or_else(|| section.plan.clone(), Rc::new),
            );
            self.widths.clear();
        }
        let plan = self.plan.as_ref()?.clone();
        let columns = font.alphabet.columns(width);
        if columns < rows::MAX_CELLS {
            return None;
        }
        if let Some((_, rows)) = self.widths.iter().find(|(cached, _)| *cached == columns) {
            return Some(CutRows {
                font,
                plan,
                rows: rows.clone(),
            });
        }
        let rows = Rc::new(plan.wrap(&section.text, columns));
        if self.widths.len() == WIDTHS {
            self.widths.remove(0);
        }
        self.widths.push((columns, rows.clone()));
        Some(CutRows { font, plan, rows })
    }
}

impl ReviewFont {
    fn new((face, size, _, line): &Face, window: &Window, cx: &App) -> Option<Self> {
        let system = cx.try_global::<ReviewFontSystem>()?;
        let alphabet = Alphabet::new(face, *size, window)?;
        let glyphs = Glyphs::new(
            system,
            window.text_system().resolve_font(face),
            (alphabet.cell, *line, alphabet.baseline(*line)),
            *size,
            window.scale_factor(),
        );
        Some(Self { alphabet, glyphs })
    }
}

struct Rows {
    review: Review,
    cut: Rc<RefCell<Cut>>,
}

struct Prepared {
    cut: CutRows,
    painted: Range<usize>,
    hitbox: Option<Hitbox>,
}

impl Element for Rows {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepared>;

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
        let face = face(window, self.review.line_height);
        let section = self.review.section.clone();
        let cut = self.cut.clone();
        let line = self.review.line_height;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let Some(width) = width else {
                return size(Pixels::ZERO, line);
            };
            let count = cut
                .borrow_mut()
                .plan(&section, width, &face, window, cx)
                .map_or(1, |cut| cut.rows.len());
            size(width, line * count as f32)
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
        cx: &mut App,
    ) -> Self::PrepaintState {
        let face = face(window, self.review.line_height);
        let prepared =
            self.cut
                .borrow_mut()
                .plan(&self.review.section, bounds.size.width, &face, window, cx);
        let Some(cut) = prepared else {
            self.review.paint.cut_text();
            return None;
        };
        let (alphabet, rows) = (&cut.font.alphabet, &cut.rows);
        let (clip, line) = (
            bounds.intersect(&window.content_mask().bounds),
            self.review.line_height,
        );
        let mut visible = 0..0;
        if clip.size.height > Pixels::ZERO && clip.size.width > Pixels::ZERO && line > Pixels::ZERO
        {
            let first = ((clip.top() - bounds.top()) / line).floor() as usize;
            let last = ((clip.bottom() - bounds.top()) / line).ceil() as usize;
            visible = rows::window(first, last, 0, rows.len());
        }
        // Draw the same bounded set of rows even for a megabyte on one line.
        let painted = if visible.is_empty() {
            0..0
        } else {
            rows::window(visible.start, visible.end, MARGIN, rows.len())
        };
        #[cfg(feature = "snapshots")]
        VISITED_ROWS.with(|most| most.set(most.get().max(painted.len())));
        let hitbox =
            (!visible.is_empty()).then(|| window.insert_hitbox(clip, HitboxBehavior::Normal));
        self.review.paint.rows(
            RowLayout {
                width: bounds.size.width,
                font: face.0,
                size: face.1,
                line,
                cell: alphabet.cell,
                rows: rows.len(),
            },
            HitRows {
                section: self.review.section.clone(),
                rows: rows.clone(),
                plan: cut.plan.clone(),
                visible,
                bounds,
                clip,
                line,
                cell: alphabet.cell,
                left: alphabet.left(bounds.left()),
            },
        );
        Some(Prepared {
            cut,
            painted,
            hitbox,
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepared: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(prepared) = prepared else { return };
        #[cfg(feature = "snapshots")]
        if self.review.id == "permission-details" {
            PAINTED_TEXT.with_borrow_mut(|report| {
                if let Some((text, underlines)) = report {
                    text.clear();
                    *underlines = 0;
                }
            });
            PAINTED_INPUT.with_borrow_mut(|report| {
                if let Some(text) = report {
                    text.clear();
                }
            });
        }
        if let Some(hitbox) = &prepared.hitbox {
            pointer::bind(&self.review, hitbox, window, cx);
        }
        let selection = self.review.scroll.selection.borrow().range();
        let color = window.text_style().color;
        let left = prepared.cut.font.alphabet.left(bounds.left());
        let line = self.review.line_height;
        for index in prepared.painted.clone() {
            let row = &prepared.cut.rows[index];
            let origin = point(left, bounds.top() + line * index as f32);
            if prepared.hitbox.as_ref().is_some_and(|hit| {
                origin.y < hit.bounds.bottom() && origin.y + line > hit.bounds.top()
            }) {
                self.paint_row(&prepared.cut, row, (origin, color), &selection, window);
            }
        }
    }
}

impl Rows {
    fn paint_row(
        &self,
        cut: &CutRows,
        row: &rows::Row,
        (origin, color): (Point<Pixels>, Hsla),
        selection: &Range<usize>,
        window: &mut Window,
    ) {
        let section = &self.review.section;
        let line = self.review.line_height;
        let font = &cut.font;
        let cell = font.alphabet.cell;
        let mut marks = section.notes.marks(row.source.start).peekable();
        if let Some(span) = selected_columns(section, &cut.plan, row, selection) {
            let at = origin + point(cell * span.start as f32, px(0.));
            window.paint_quad(fill(
                Bounds::new(at, size(cell * span.len() as f32, line)),
                self.review.selection_color,
            ));
        }
        let mut x = origin.x;
        #[cfg(feature = "snapshots")]
        let recording =
            self.review.id == "permission-details" && PAINTED_TEXT.with_borrow(Option::is_some);
        for piece in cut.plan.pieces(&section.text, row) {
            let at = point(x, origin.y);
            let drawn = font.paint_piece(&piece, at, line, color, window);
            while marks.peek().is_some_and(|mark| mark.end <= piece.start) {
                marks.next();
            }
            let marked = marks
                .peek()
                .is_some_and(|mark| mark.start < piece.start + piece.text.len());
            if marked {
                let from = point(x, origin.y + line - px(2.));
                window.paint_quad(fill(
                    Bounds::new(from, size(cell * piece.cells as f32, px(1.))),
                    color,
                ));
            }
            #[cfg(feature = "snapshots")]
            if recording && drawn {
                PAINTED_TEXT.with_borrow_mut(|report| {
                    if let Some((text, underlines)) = report {
                        text.push_str(&piece.display());
                        *underlines += usize::from(marked);
                    }
                });
            }
            #[cfg(feature = "snapshots")]
            if drawn
                && matches!(
                    self.review.id,
                    "permission-full-input" | "permission-assignment"
                )
            {
                PAINTED_INPUT.with_borrow_mut(|report| {
                    if let Some(text) = report {
                        text.push_str(&piece.display());
                    }
                });
            }
            if !drawn {
                self.review.paint.cut_text();
                window.request_animation_frame();
            }
            x += cell * piece.cells as f32;
        }
    }
}

fn selected_columns(
    section: &Section,
    plan: &rows::Text,
    row: &rows::Row,
    selection: &Range<usize>,
) -> Option<Range<usize>> {
    if selection.is_empty()
        || section.start + row.source.start >= selection.end
        || section.start + row.source.end <= selection.start
    {
        return None;
    }
    let mut column = 0;
    let mut selected = None;
    for piece in plan.pieces(&section.text, row) {
        let offset = section.start + piece.start;
        if offset < selection.end && offset + piece.text.len() > selection.start {
            let span: &mut Range<usize> = selected.get_or_insert(column..column);
            span.end = column + piece.cells;
        }
        column += piece.cells;
    }
    selected
}

impl ReviewFont {
    fn paint_piece(
        &self,
        piece: &Piece<'_>,
        origin: Point<Pixels>,
        line: Pixels,
        color: Hsla,
        window: &mut Window,
    ) -> bool {
        let display = piece.display();
        if matches!(piece.kind, Kind::Escape | Kind::LineBreak) {
            let at = origin + point(px(0.), px(1.));
            let bounds = Bounds::new(
                at,
                size(self.alphabet.cell * piece.cells as f32, line - px(2.)),
            );
            window.paint_quad(outline(bounds, color.opacity(0.45), BorderStyle::Solid));
            self.alphabet.paint(&display, origin, line, color, window);
        } else if display.is_ascii() {
            self.alphabet.paint(&display, origin, line, color, window);
        } else if let Some(run) = self.glyphs.get(&display, piece.cells) {
            return run.paint(
                point(origin.x, self.glyphs.snap_top(origin.y)),
                color,
                window,
            );
        } else {
            return false;
        }
        true
    }
}

fn face(window: &Window, line: Pixels) -> Face {
    let style = window.text_style();
    (
        style.font(),
        style.font_size.to_pixels(window.rem_size()),
        window.scale_factor().to_bits(),
        line,
    )
}

#[cfg(feature = "snapshots")]
thread_local! {
    static VISITED_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PAINTED_TEXT: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
    static PAINTED_INPUT: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[cfg(feature = "snapshots")]
pub(crate) fn record_permission_text() {
    PAINTED_TEXT.set(Some((String::new(), 0)));
    PAINTED_INPUT.set(Some(String::new()));
}

/// The full input's (or a launch's assignment's) rows painted since the
/// last frame began, as displayed.
#[cfg(feature = "snapshots")]
pub(crate) fn take_permission_input_text() -> String {
    PAINTED_INPUT.take().unwrap_or_default()
}

#[cfg(feature = "snapshots")]
pub(crate) fn take_permission_text() -> (String, usize) {
    PAINTED_TEXT.take().unwrap_or_default()
}

/// Bounds the review rows visited per layout pass. The alphabet is
/// prepared once per face and the rows need no contextual shaping.
#[cfg(feature = "snapshots")]
pub(crate) fn take_visited_rows() -> usize {
    VISITED_ROWS.with(|shaped| shaped.replace(0))
}

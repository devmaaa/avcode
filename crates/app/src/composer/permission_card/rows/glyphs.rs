//! Isolated graphemes shaped with the app's system fallback. Fit their
//! actual device-pixel ink inside the cells the pure row plan assigned.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::*;

pub(crate) struct ReviewFontSystem(pub(crate) Arc<dyn PlatformTextSystem>);

impl Global for ReviewFontSystem {}

const CACHE_LIMIT: usize = 1024;
/// The smallest share of the review's size a letter under stacked marks is
/// drawn at. Marks of ordinary words need no shrinking at all.
const READABLE_SCALE: f32 = 0.75;

pub(super) struct Glyphs {
    system: Arc<dyn PlatformTextSystem>,
    primary: FontId,
    last_resort: Vec<FontId>,
    cell: f32,
    height: f32,
    baseline: f32,
    scale: f32,
    size: Pixels,
    cache: RefCell<HashMap<String, Option<Rc<Run>>>>,
}

pub(super) struct Run {
    glyphs: Vec<PositionedGlyph>,
    size: Pixels,
}

struct PositionedGlyph {
    font: FontId,
    id: GlyphId,
    color: bool,
    at: Point<Pixels>,
}

#[derive(Clone, Copy)]
struct Ink {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Ink {
    fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

impl Glyphs {
    pub(super) fn new(
        system: &ReviewFontSystem,
        primary: FontId,
        (cell, line, baseline): (Pixels, Pixels, Pixels),
        size: Pixels,
        scale: f32,
    ) -> Self {
        // The font the platform falls back to when nothing covers a
        // character: a cluster shaped into it is a box, not a glyph.
        let last_resort = crate::composer::glyph_coverage::last_resort(system.0.as_ref(), primary)
            .into_iter()
            .collect();
        Self {
            system: system.0.clone(),
            primary,
            last_resort,
            cell: f32::from(cell) * scale,
            height: f32::from(line) * scale,
            baseline: f32::from(baseline) * scale,
            size,
            scale,
            cache: RefCell::default(),
        }
    }

    pub(super) fn get(&self, text: &str, columns: usize) -> Option<Rc<Run>> {
        let mut cache = self.cache.borrow_mut();
        if let Some(cached) = cache.get(text) {
            return cached.clone();
        }
        let run = self.fit(text, columns).map(Rc::new);
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(text.to_owned(), run.clone());
        run
    }

    fn fit(&self, text: &str, columns: usize) -> Option<Run> {
        let layout = self.system.layout_line(
            text,
            self.size,
            &[FontRun {
                len: text.len(),
                font_id: self.primary,
            }],
        );
        let glyphs: Vec<_> = layout
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| (run.font_id, glyph)))
            .collect();
        if glyphs.is_empty()
            || glyphs
                .iter()
                .any(|(font, glyph)| glyph.id.0 == 0 || self.last_resort.contains(font))
        {
            return None;
        }
        // An unjoined fallback emoji can otherwise silently discard ZWJ.
        if text.contains('\u{200d}') && !matches!(glyphs.as_slice(), [(_, glyph)] if glyph.is_emoji)
        {
            return None;
        }
        let width = self.cell * columns as f32;
        let mut scale = 1.;
        for attempt in 0..4 {
            let (ink, mut run) = self.measure(&glyphs, scale)?;
            let (drawn_width, drawn_height) = (ink.right - ink.left, ink.bottom - ink.top);
            // Marks stacked on one letter would shrink it below a readable
            // size: draw the code points instead, like any undrawable cluster.
            if attempt == 0
                && (self.height - 4.) / drawn_height < READABLE_SCALE
                && crate::permission::rows::has_marks(text)
            {
                return None;
            }
            if drawn_width <= width && drawn_height <= self.height - 3. {
                let x = ((width - drawn_width) / 2.).floor() - ink.left;
                let y = self
                    .baseline
                    .clamp(-ink.top, self.height.floor() - 3. - ink.bottom)
                    .floor();
                for glyph in &mut run.glyphs {
                    glyph.at = point(
                        px((f32::from(glyph.at.x) + x) / self.scale),
                        px((f32::from(glyph.at.y) + y) / self.scale),
                    );
                }
                return Some(run);
            }
            scale *= ((width - 1.) / drawn_width)
                .min((self.height - 4.) / drawn_height)
                .min(0.92);
        }
        None
    }

    fn measure(&self, glyphs: &[(FontId, &ShapedGlyph)], zoom: f32) -> Option<(Ink, Run)> {
        let size = self.size * zoom;
        let mut merged: Option<Ink> = None;
        let mut positioned = Vec::with_capacity(glyphs.len());
        for &(font_id, glyph) in glyphs {
            let raster = self
                .system
                .glyph_raster_bounds(&RenderGlyphParams {
                    font_id,
                    glyph_id: glyph.id,
                    font_size: size,
                    subpixel_variant: Point::default(),
                    scale_factor: self.scale,
                    is_emoji: glyph.is_emoji,
                    subpixel_rendering: false,
                    dilation: 0,
                })
                .ok()?;
            let at = glyph
                .position
                .map(|value| px((f32::from(value) * zoom * self.scale).round()));
            let left = raster.left().0 as f32 + f32::from(at.x);
            let top = raster.top().0 as f32 + f32::from(at.y);
            let ink = Ink {
                left,
                top,
                right: left + raster.size.width.0 as f32,
                bottom: top + raster.size.height.0 as f32,
            };
            merged = Some(merged.map_or(ink, |seen| seen.union(ink)));
            positioned.push(PositionedGlyph {
                font: font_id,
                id: glyph.id,
                color: glyph.is_emoji,
                at,
            });
        }
        Some((
            merged?,
            Run {
                glyphs: positioned,
                size,
            },
        ))
    }

    pub(super) fn snap_top(&self, top: Pixels) -> Pixels {
        px((f32::from(top) * self.scale).ceil() / self.scale)
    }
}

impl Run {
    pub(super) fn paint(&self, origin: Point<Pixels>, color: Hsla, window: &mut Window) -> bool {
        let mut drawn = true;
        for glyph in &self.glyphs {
            let at = origin + glyph.at;
            let result = if glyph.color {
                window.paint_emoji(at, glyph.font, glyph.id, self.size)
            } else {
                window.paint_glyph(at, glyph.font, glyph.id, self.size, color)
            };
            drawn &= result.is_ok();
        }
        drawn
    }
}

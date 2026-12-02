//! Shape only the finite alphabet. Each glyph has an independent cell, so
//! the glyphs of an arbitrary row can never join or change each other's
//! positions. The row plan uses this same cell width.

use gpui_kit::*;

pub(super) struct Alphabet {
    glyphs: Vec<Glyph>,
    pub(super) cell: Pixels,
    inset: Pixels,
    edge: Pixels,
    baseline: Pixels,
    size: Pixels,
    scale: f32,
}

struct Glyph {
    font: FontId,
    id: GlyphId,
    ink: Bounds<Pixels>,
    advance: Pixels,
}

impl Alphabet {
    pub(super) fn new(font: &Font, size: Pixels, window: &Window) -> Option<Self> {
        let scale = window.scale_factor();
        let glyphs = ('!'..='~')
            .chain(['⟨', '⟩'])
            .map(|character| Glyph::new(character, font, size, window))
            .collect::<Option<Vec<_>>>()?;

        // CoreText rounds to device pixels and GPUI pads that raster by
        // one pixel. Reserve three device pixels for those operations.
        let pad = px(3. / scale);
        let mut inset = px(0.);
        let mut right = px(0.);
        let mut top = px(0.);
        let mut bottom = px(0.);
        for glyph in &glyphs {
            inset = inset.max(-glyph.ink.left());
            right = right.max(glyph.advance.max(glyph.ink.right()));
            top = top.max(glyph.ink.bottom() + pad);
            bottom = bottom.max(-glyph.ink.top() + pad);
        }
        let snap = |value: Pixels| px((f32::from(value) * scale).ceil() / scale);
        Some(Self {
            glyphs,
            cell: snap(inset + right),
            inset,
            edge: pad,
            baseline: (top - bottom) / 2.,
            size,
            scale,
        })
    }

    pub(super) fn left(&self, x: Pixels) -> Pixels {
        px((f32::from(x) * self.scale).ceil() / self.scale) + self.edge
    }

    pub(super) fn columns(&self, width: Pixels) -> usize {
        // A layout rect can start at a fractional device pixel. Its
        // interior text origin is rounded up by at most a device pixel.
        ((width - self.edge * 2. - px(1. / self.scale)) / self.cell).floor() as usize
    }

    pub(super) fn baseline(&self, line: Pixels) -> Pixels {
        line / 2. + self.baseline
    }

    pub(super) fn paint(
        &self,
        text: &str,
        origin: Point<Pixels>,
        line_height: Pixels,
        color: Hsla,
        window: &mut Window,
    ) {
        let baseline = origin.y + self.baseline(line_height);
        for (column, character) in text.chars().enumerate() {
            let index = match character {
                '!'..='~' => character as usize - b'!' as usize,
                '⟨' => 94,
                '⟩' => 95,
                _ => continue,
            };
            let glyph = &self.glyphs[index];
            let origin = point(origin.x + self.inset + self.cell * column as f32, baseline);
            let _ = window.paint_glyph(origin, glyph.font, glyph.id, self.size, color);
        }
    }
}

impl Glyph {
    fn new(character: char, font: &Font, size: Pixels, window: &Window) -> Option<Self> {
        let text = SharedString::from(character.to_string());
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let system = window.text_system();
        let shaped = system.shape_line(text, size, &[run], None);
        let [run] = shaped.runs.as_slice() else {
            return None;
        };
        let [glyph] = run.glyphs.as_slice() else {
            return None;
        };
        if glyph.id.0 == 0 || glyph.is_emoji {
            return None;
        }
        let ink = system
            .typographic_bounds(run.font_id, size, character)
            .ok()?;
        if ink.size.width <= Pixels::ZERO || ink.size.height <= Pixels::ZERO {
            return None;
        }
        Some(Self {
            font: run.font_id,
            id: glyph.id,
            ink,
            advance: shaped.width(),
        })
    }
}

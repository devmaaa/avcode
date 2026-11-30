//! The chart's own colours: twelve series colours for light and for dark, the grid and
//! the baseline. Everything else a chart draws wears the theme's text and border tokens.
//!
//! The first eight slots were checked with an OKLab colour-vision-deficiency validator
//! against the thread backgrounds: every adjacent pair stays apart under deuteranopia,
//! protanopia and tritanopia (ΔE ≥ 8) and under normal vision (ΔE ≥ 15), every slot is
//! inside the lightness band and at least 3:1 against the background. The order is part
//! of that check: blue, orange, teal, ochre, magenta, green, violet, red. Slots nine to
//! twelve only appear in charts with nine or more series, which always carry a legend,
//! the hover readout and the copied table, so identity never rests on colour alone.

use gpui_kit::{Hsla, rgb};

/// Series colours on the light thread background.
pub(crate) const LIGHT_SERIES: [u32; 12] = [
    0x3a72c8, 0xd8743a, 0x1f9a83, 0xa8870f, 0xc2559b, 0x4e8f2d, 0x7a5cd0, 0xd04b4b, 0x2d8fb8,
    0x5f7488, 0xb0607a, 0xa0683a,
];

/// The same hues stepped for the dark thread background.
pub(crate) const DARK_SERIES: [u32; 12] = [
    0x5b93e6, 0xe08048, 0x2fae95, 0xb8921c, 0xd86aae, 0x6fae49, 0x9a82ea, 0xe46464, 0x45aad6,
    0x8a9db0, 0xd07f9a, 0xc88a52,
];

/// Colour of series `index` (zero-based), in a fixed order, never cycled within twelve.
pub(crate) fn series_color(index: usize, dark: bool) -> Hsla {
    let table = if dark { &DARK_SERIES } else { &LIGHT_SERIES };
    rgb(table[index % table.len()]).into()
}

/// Grid lines: the theme's hairline, barely there.
pub(crate) fn grid_color(border: Hsla, dark: bool) -> Hsla {
    border.opacity(if dark { 0.55 } else { 0.7 })
}

/// The zero baseline: firmer than the grid, quieter than text.
pub(crate) fn baseline_color(muted_foreground: Hsla, dark: bool) -> Hsla {
    muted_foreground.opacity(if dark { 0.45 } else { 0.4 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::tokens::Palette;

    fn luminance(r: f32, g: f32, b: f32) -> f32 {
        let channel = |c: f32| {
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }

    fn hex_luminance(hex: u32) -> f32 {
        let c = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.0;
        luminance(c(16), c(8), c(0))
    }

    #[test]
    fn every_series_colour_has_graphic_contrast_on_the_thread_background() {
        for (dark, table) in [(false, &LIGHT_SERIES), (true, &DARK_SERIES)] {
            let bg = Palette::for_mode(dark).surface.window.background;
            let bg = luminance(bg.r, bg.g, bg.b);
            for (index, &color) in table.iter().enumerate() {
                let fg = hex_luminance(color);
                let (hi, lo) = if fg > bg { (fg, bg) } else { (bg, fg) };
                let ratio = (hi + 0.05) / (lo + 0.05);
                assert!(
                    ratio >= 3.0,
                    "dark={dark} slot {index} {color:06x}: {ratio:.2}"
                );
            }
        }
    }
}

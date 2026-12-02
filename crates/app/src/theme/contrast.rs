//! Pure WCAG 2.1 contrast calculation and automated checks over all theme token pairs.
//!
//! Body text pairs require at least `4.5:1` (WCAG AA normal text); graphical
//! marks, icons and large headings require at least `3.0:1`.

use gpui_kit::Rgba;

use super::tokens::{Palette, StateTone};

/// Minimum WCAG AA contrast ratio for normal body and small text.
pub(crate) const MIN_BODY_CONTRAST: f64 = 4.5;
/// Minimum WCAG AA contrast ratio for graphical marks, icons and large text.
pub(crate) const MIN_MARK_CONTRAST: f64 = 3.0;

/// One failed contrast check reported by [`audit_palette`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ContrastViolation {
    pub(crate) pair: String,
    pub(crate) ratio: f64,
    pub(crate) minimum: f64,
}

/// Alpha-composite `foreground` over an opaque `background`.
#[must_use]
pub(crate) fn composite_over(foreground: Rgba, background: Rgba) -> Rgba {
    let a = foreground.a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    Rgba {
        r: foreground.r * a + background.r * inv,
        g: foreground.g * a + background.g * inv,
        b: foreground.b * a + background.b * inv,
        a: 1.0,
    }
}

/// Compute WCAG 2.1 relative luminance for an opaque sRGB color.
#[must_use]
pub(crate) fn relative_luminance(color: Rgba) -> f64 {
    let linear = |channel: f32| {
        let srgb = f64::from(channel.clamp(0.0, 1.0));
        if srgb <= 0.03928 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

/// Compute the WCAG 2.1 contrast ratio between `foreground` (composited over
/// `background` if translucent) and `background`.
#[must_use]
pub(crate) fn contrast_ratio(foreground: Rgba, background: Rgba) -> f64 {
    let fg = composite_over(foreground, background);
    let bg = Rgba {
        a: 1.0,
        ..background
    };
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Audit every text, accent and state pair in `palette` against WCAG thresholds.
#[must_use]
pub(crate) fn audit_palette(palette: &Palette) -> Vec<ContrastViolation> {
    let mut violations = Vec::new();
    let mode = if palette.dark { "dark" } else { "light" };
    let surfaces = [
        ("window", palette.surface.window.background),
        ("sidebar", palette.surface.sidebar.background),
        ("raised", palette.surface.raised.background),
        ("sunken", palette.surface.sunken.background),
        ("overlay", palette.surface.overlay.background),
    ];
    let text_roles = [
        ("text.primary", palette.text.primary),
        ("text.secondary", palette.text.secondary),
        ("text.muted", palette.text.muted),
        ("text.link", palette.text.link),
    ];
    for (surface_name, bg) in surfaces {
        for (text_name, fg) in text_roles {
            check(
                &mut violations,
                format!("{mode} {text_name} on {surface_name}"),
                fg,
                bg,
                MIN_BODY_CONTRAST,
            );
        }
    }
    check(
        &mut violations,
        format!("{mode} text.on_accent on accent.fill"),
        palette.text.on_accent,
        palette.accent.fill,
        MIN_BODY_CONTRAST,
    );
    check(
        &mut violations,
        format!("{mode} text.on_accent on accent.hover"),
        palette.text.on_accent,
        palette.accent.hover,
        MIN_BODY_CONTRAST,
    );
    check(
        &mut violations,
        format!("{mode} text.on_accent on accent.active"),
        palette.text.on_accent,
        palette.accent.active,
        MIN_BODY_CONTRAST,
    );
    check(
        &mut violations,
        format!("{mode} text.link on accent.soft"),
        palette.text.link,
        palette.accent.soft,
        MIN_BODY_CONTRAST,
    );
    check(
        &mut violations,
        format!("{mode} text.primary on accent.selection"),
        palette.text.primary,
        palette.accent.selection,
        MIN_BODY_CONTRAST,
    );
    check(
        &mut violations,
        format!("{mode} accent.focus_ring on window"),
        palette.accent.focus_ring,
        palette.surface.window.background,
        MIN_MARK_CONTRAST,
    );
    check_states(palette, mode, &mut violations);
    check_brands(palette, mode, &mut violations);
    violations
}

/// A harness mark sits on the chassis (the sidebar's child rows, the
/// Recessed Well) and on the canvas (the title row): a mark needs 3:1 on both.
fn check_brands(palette: &Palette, mode: &str, violations: &mut Vec<ContrastViolation>) {
    let brands = [
        ("claude", palette.brand.claude),
        ("codex", palette.brand.codex),
        ("antigravity", palette.brand.antigravity),
    ];
    let grounds = [
        ("window", palette.surface.window.background),
        ("sidebar", palette.surface.sidebar.background),
        ("raised", palette.surface.raised.background),
    ];
    for (brand, mark) in brands {
        for (ground, background) in grounds {
            check(
                violations,
                format!("{mode} brand.{brand} on {ground}"),
                mark,
                background,
                MIN_MARK_CONTRAST,
            );
        }
    }
}

fn check_states(palette: &Palette, mode: &str, violations: &mut Vec<ContrastViolation>) {
    let tones: [(&str, StateTone); 5] = [
        ("working", palette.state.working),
        ("attention", palette.state.attention),
        ("success", palette.state.success),
        ("failure", palette.state.failure),
        ("neutral", palette.state.neutral),
    ];
    for (name, tone) in tones {
        check(
            violations,
            format!("{mode} state.{name}.foreground on state.{name}.background"),
            tone.foreground,
            tone.background,
            MIN_BODY_CONTRAST,
        );
        check(
            violations,
            format!("{mode} state.{name}.foreground on window"),
            tone.foreground,
            palette.surface.window.background,
            MIN_BODY_CONTRAST,
        );
        check(
            violations,
            format!("{mode} state.{name}.foreground on raised"),
            tone.foreground,
            palette.surface.raised.background,
            MIN_BODY_CONTRAST,
        );
        check(
            violations,
            format!("{mode} state.{name}.mark on state.{name}.background"),
            tone.mark,
            tone.background,
            MIN_MARK_CONTRAST,
        );
        check(
            violations,
            format!("{mode} state.{name}.mark on window"),
            tone.mark,
            palette.surface.window.background,
            MIN_MARK_CONTRAST,
        );
    }
}

fn check(violations: &mut Vec<ContrastViolation>, pair: String, fg: Rgba, bg: Rgba, minimum: f64) {
    let ratio = contrast_ratio(fg, bg);
    if ratio < minimum {
        violations.push(ContrastViolation {
            pair,
            ratio,
            minimum,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::tokens::{DARK, LIGHT, hex};

    #[test]
    fn contrast_math_matches_wcag_reference_points() {
        let bw = contrast_ratio(hex(0x000000), hex(0xffffff));
        assert!((bw - 21.0).abs() < 0.01);
        let same = contrast_ratio(hex(0x777777), hex(0x777777));
        assert!((same - 1.0).abs() < 0.001);
    }

    #[test]
    fn every_light_and_dark_token_pair_meets_wcag_contrast() {
        for palette in [&LIGHT, &DARK] {
            let violations = audit_palette(palette);
            assert!(
                violations.is_empty(),
                "contrast violations detected: {violations:#?}"
            );
        }
    }
}

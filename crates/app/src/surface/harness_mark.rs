//! The harness marks: the approved prototype's three neutral glyphs (a
//! spark for Claude Code, a ringed hexagon for Codex, an arch for
//! Antigravity), tinted with the harness's brand token. A mark never
//! stands alone: its row or tooltip names the harness in words.

use avcode_events::{DriverSpec, Harness, ThreadSummary};
use gpui_kit::{Pixels, Rgba, Styled as _, Svg, svg};

use crate::theme::tokens::Palette;

const CLAUDE: &str = "avcode/harness/claude.svg";
const CODEX: &str = "avcode/harness/codex.svg";
const ANTIGRAVITY: &str = "avcode/harness/antigravity.svg";
/// A harness the app does not know keeps a neutral mark.
const UNKNOWN: &str = "icons/bot.svg";

const CLAUDE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="1.55" stroke-linecap="round"><path d="M8 2.2v11.6M2.2 8h11.6M3.9 3.9l8.2 8.2M12.1 3.9l-8.2 8.2"/></svg>"#;
const CODEX_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="5.3"/><path d="M5.4 6.2 8 4.7l2.6 1.5v3.6L8 11.3 5.4 9.8V6.2Z"/></svg>"#;
const ANTIGRAVITY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3.2 12.4 8 3.2l4.8 9.2"/><path d="M5.4 9.6c1.6-.9 3.6-.9 5.2 0"/></svg>"#;

/// The bytes of a mark the app's asset source serves, by its path.
pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    match path {
        CLAUDE => Some(CLAUDE_SVG),
        CODEX => Some(CODEX_SVG),
        ANTIGRAVITY => Some(ANTIGRAVITY_SVG),
        _ => None,
    }
}

/// The harness a thread runs on: a delegated thread's own, else its
/// driver's. A scripted thread names none.
pub(crate) fn harness_of(summary: &ThreadSummary) -> Harness {
    summary
        .delegated_harness
        .unwrap_or(match summary.info.driver {
            DriverSpec::Claude => Harness::ClaudeCode,
            DriverSpec::Codex => Harness::Codex,
            DriverSpec::Antigravity => Harness::Antigravity,
            DriverSpec::Scripted { .. } | DriverSpec::Unknown => Harness::Unknown,
        })
}

/// The glyph's path and its tint for `harness`.
pub(crate) fn of(harness: Harness, palette: &Palette) -> (&'static str, Rgba) {
    match harness {
        Harness::ClaudeCode => (CLAUDE, palette.brand.claude),
        Harness::Codex => (CODEX, palette.brand.codex),
        Harness::Antigravity => (ANTIGRAVITY, palette.brand.antigravity),
        Harness::Unknown => (UNKNOWN, palette.text.muted),
    }
}

/// The mark of `harness` at `size`.
pub(crate) fn harness_mark(harness: Harness, size: Pixels, palette: &Palette) -> Svg {
    let (path, tint) = of(harness, palette);
    svg().path(path).flex_none().size(size).text_color(tint)
}

#[cfg(test)]
mod tests {
    use super::{Harness, asset, of};
    use crate::theme::tokens::LIGHT;

    #[test]
    fn every_known_harness_has_a_served_mark() {
        for harness in [Harness::ClaudeCode, Harness::Codex, Harness::Antigravity] {
            let (path, _) = of(harness, &LIGHT);
            assert!(asset(path).is_some(), "{harness:?} has no served mark");
        }
        assert!(asset(of(Harness::Unknown, &LIGHT).0).is_none());
    }
}

//! Which grapheme clusters the platform can draw with a real glyph, by the
//! text system's own font fallback. The macOS text system reports no missing
//! glyphs (`PlatformTextSystem::set_missing_glyph_sink` is not implemented
//! there), and its last-resort font cannot be found by name. So the font it
//! falls back to when nothing covers a character is found by shaping
//! U+10FFFF, which is never assigned; a cluster shaped into that font, or to
//! glyph 0, has no glyph and is spelled as code points instead of drawn as
//! a box.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Weak};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::permission::rows::Spell;

use super::permission_card::ReviewFontSystem;

/// A code point that no font will ever cover.
const NEVER_ASSIGNED: &str = "\u{10ffff}";
const CACHE_LIMIT: usize = 4096;

/// The font the text system falls back to when no font covers a cluster.
pub(crate) fn last_resort(system: &dyn PlatformTextSystem, primary: FontId) -> Option<FontId> {
    let layout = system.layout_line(
        NEVER_ASSIGNED,
        px(13.),
        &[FontRun {
            len: NEVER_ASSIGNED.len(),
            font_id: primary,
        }],
    );
    layout.runs.first().map(|run| run.font_id)
}

/// Whether the text system draws `cluster` with real glyphs. Without the
/// platform text system (unit tests) everything counts as drawable.
pub(crate) fn drawable(cluster: &str, cx: &App) -> bool {
    if cluster.is_ascii() {
        return true;
    }
    let Some(system) = cx.try_global::<ReviewFontSystem>() else {
        return true;
    };
    // Font ids belong to one text system, and the answer to one primary
    // font: either changing starts the cache again. The weak reference
    // keeps a dropped system's address from being reused while it is held.
    let family = cx.theme().font_family.clone();
    COVERAGE.with_borrow_mut(|coverage| {
        let same = coverage.owner.as_ref().is_some_and(|(owner, owned)| {
            owner.strong_count() > 0
                && std::ptr::addr_eq(owner.as_ptr(), Arc::as_ptr(&system.0))
                && *owned == family
        });
        if !same {
            *coverage = Coverage {
                owner: Some((Arc::downgrade(&system.0), family.clone())),
                ..Coverage::default()
            };
        }
        if let Some(&known) = coverage.clusters.get(cluster) {
            return known;
        }
        let primary = *coverage.primary.get_or_insert_with(|| {
            system
                .0
                .font_id(&font(family.clone()))
                .or_else(|_| system.0.font_id(&font(".SystemUIFont")))
                .ok()
        });
        // Without a font to shape with, nothing is known to be missing.
        let Some(primary) = primary else {
            return true;
        };
        let fallback = *coverage
            .last_resort
            .get_or_insert_with(|| last_resort(system.0.as_ref(), primary));
        let layout = system.0.layout_line(
            cluster,
            px(13.),
            &[FontRun {
                len: cluster.len(),
                font_id: primary,
            }],
        );
        let known = layout.runs.iter().all(|run| {
            Some(run.font_id) != fallback && run.glyphs.iter().all(|glyph| glyph.id.0 != 0)
        });
        if coverage.clusters.len() >= CACHE_LIMIT {
            coverage.clusters.clear();
        }
        coverage.clusters.insert(cluster.to_owned(), known);
        known
    })
}

/// The code points of every cluster in `values` that has no glyph, spelled
/// as code points wherever they stand.
pub(crate) fn undrawable<'a>(values: impl IntoIterator<Item = &'a str>, cx: &App) -> Spell {
    use unicode_segmentation::UnicodeSegmentation as _;
    let mut spell = Spell::new();
    for value in values {
        for cluster in value.graphemes(true) {
            if !drawable(cluster, cx) {
                spell.extend(cluster.chars().filter(|character| !character.is_ascii()));
            }
        }
    }
    spell
}

#[derive(Default)]
struct Coverage {
    /// The text system and the primary font family the answers are for.
    owner: Option<(Weak<dyn PlatformTextSystem>, SharedString)>,
    primary: Option<Option<FontId>>,
    last_resort: Option<Option<FontId>>,
    clusters: HashMap<String, bool>,
}

thread_local! {
    static COVERAGE: RefCell<Coverage> = RefCell::default();
}

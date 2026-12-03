//! Typographic scale, spacing rhythm, concentric radii, borders, icons and control sizing.
//!
//! All numeric visual constants for the app live here or in [`crate::theme`] so
//! views never embed magic pixel literals.

use gpui_kit::{FontWeight, Pixels, px};

/// One step in the typographic scale: font size, weight and line height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextStyle {
    pub(crate) size: Pixels,
    pub(crate) weight: FontWeight,
    pub(crate) line_height: Pixels,
}

/// Complete type scale for desktop developer-tool density.
///
/// Body prose sits at 14px / 21px (1.5x line height) for sustained reading;
/// chrome labels use 13px medium; metadata and code never drop below 12px.
pub(crate) mod typography {
    use super::{FontWeight, TextStyle, px};

    /// View headings, dialog titles and empty-state prompts.
    pub(crate) const TITLE: TextStyle = TextStyle {
        size: px(18.),
        weight: FontWeight::SEMIBOLD,
        line_height: px(24.),
    };

    /// The title bar's line: a 13 point title beside its 11.5 point meta
    /// (19.5px).
    pub(crate) const LABEL_LINE: super::Pixels = px(19.5);

    /// Section headers, card titles and thread headers.
    pub(crate) const HEADING: TextStyle = TextStyle {
        size: px(15.),
        weight: FontWeight::SEMIBOLD,
        line_height: px(21.),
    };

    /// Conversation prose and primary reading copy.
    pub(crate) const BODY: TextStyle = TextStyle {
        size: px(14.),
        weight: FontWeight::NORMAL,
        line_height: px(21.),
    };

    /// Toolbar titles, buttons, form field labels and sidebar items.
    pub(crate) const LABEL: TextStyle = TextStyle {
        size: px(13.),
        weight: FontWeight::MEDIUM,
        line_height: px(18.),
    };

    /// Timestamps, counts, badges and secondary captions.
    pub(crate) const SMALL: TextStyle = TextStyle {
        size: px(12.),
        weight: FontWeight::NORMAL,
        line_height: px(17.),
    };

    /// Conversation prose and the composer's text: 13.5 / 1.58.
    pub(crate) const PROSE: TextStyle = TextStyle {
        size: px(13.5),
        weight: FontWeight::NORMAL,
        line_height: px(21.33),
    };

    /// A thread's title in the sidebar: 12.5 / 1.5, a touch above normal.
    pub(crate) const ROW: TextStyle = TextStyle {
        size: px(12.5),
        weight: FontWeight(450.),
        line_height: px(18.75),
    };

    /// Buttons, pills and the bar's controls: 12 medium.
    pub(crate) const CONTROL: TextStyle = TextStyle {
        size: px(12.),
        weight: FontWeight::MEDIUM,
        line_height: px(18.),
    };

    /// Secondary labels: folder names, captions, tab labels (11.5).
    pub(crate) const CAPTION: TextStyle = TextStyle {
        size: px(11.5),
        weight: FontWeight::NORMAL,
        line_height: px(17.25),
    };

    /// Section labels and footers (11).
    pub(crate) const MICRO: TextStyle = TextStyle {
        size: px(11.),
        weight: FontWeight::NORMAL,
        line_height: px(16.5),
    };

    /// Times and counts at the end of a row (10.5, tabular).
    pub(crate) const STAMP: TextStyle = TextStyle {
        size: px(10.5),
        weight: FontWeight::NORMAL,
        line_height: px(15.75),
    };

    /// Monospace inside a card: a permission target, inline code (11.5 / 18).
    pub(crate) const CODE_SMALL: TextStyle = TextStyle {
        size: px(11.5),
        weight: FontWeight::NORMAL,
        line_height: px(18.),
    };

    /// The glyphs on a key cap (9.5 medium).
    pub(crate) const KEY: TextStyle = TextStyle {
        size: px(9.5),
        weight: FontWeight::MEDIUM,
        line_height: px(9.5),
    };

    /// Monospace code, diffs, terminal output and file paths.
    pub(crate) const CODE: TextStyle = TextStyle {
        size: px(12.5),
        weight: FontWeight::NORMAL,
        line_height: px(19.),
    };
}

/// 4px-based spacing rhythm shared across layout, cards and controls.
pub(crate) mod space {
    use super::{Pixels, px};

    /// Micro optical gap (2px): adjacent icon pairs or hairline nudges.
    pub(crate) const XXS: Pixels = px(2.);
    /// Tight inset (4px): compact padding, inline element separation.
    pub(crate) const XS: Pixels = px(4.);
    /// Base gap (8px): control groups, card internals, list item gaps.
    pub(crate) const SM: Pixels = px(8.);
    /// Medium rhythm (12px): card padding, row padding, section controls.
    pub(crate) const MD: Pixels = px(12.);
    /// Comfortable inset (16px): panel padding, dialog edges, card gutters.
    pub(crate) const LG: Pixels = px(16.);
    /// Section separation (24px): distinct groups and modal padding.
    pub(crate) const XL: Pixels = px(24.);
    /// Inline code's side padding (5px).
    pub(crate) const INLINE_CODE: Pixels = px(5.);
    /// Generous page margin (32px).
    pub(crate) const XXL: Pixels = px(32.);
}

/// Corner radii designed to nest concentrically (`inner = outer - padding`).
pub(crate) mod radius {
    use super::{Pixels, px};

    /// Key caps and other marks smaller than a control (4px).
    pub(crate) const XS: Pixels = px(4.);
    /// Inline code in prose (5px).
    pub(crate) const INLINE_CODE: Pixels = px(5.);
    /// The milled key cap (4.5px).
    pub(crate) const KEY: Pixels = px(4.5);
    /// Small controls, icon buttons, inline tags (6px).
    pub(crate) const SM: Pixels = px(6.);
    /// Inputs, compact surfaces, composer wells (10px).
    pub(crate) const MD: Pixels = px(10.);
    /// Texture cards, permission cards, tool containers (14px).
    pub(crate) const LG: Pixels = px(14.);
    /// Floating overlays, command switcher, confirmation modals (18px).
    pub(crate) const XL: Pixels = px(18.);
    /// Full pill rounding for status badges and counters.
    pub(crate) const PILL: Pixels = px(9999.);

    /// Maximum inset distance over which concentric radius math stays visually coupled.
    /// Beyond 24px of padding, inner surfaces read as independent layers.
    pub(crate) const CONCENTRIC_MAX_INSET: Pixels = px(24.);
}

/// Compute the concentric inner radius for a rounded container nested inside
/// an outer rounded surface separated by `inset` (border thickness + padding).
///
/// Formula: `(outer - inset).max(0px)`. When `inset` is zero or negative, returns
/// `outer.max(0px)`.
#[must_use]
pub(crate) fn concentric_radius(outer: Pixels, inset: Pixels) -> Pixels {
    let outer_val = f32::from(outer).max(0.);
    let inset_val = f32::from(inset).max(0.);
    px((outer_val - inset_val).max(0.))
}

/// Border widths, including a device-pixel hairline helper for Retina displays.
pub(crate) mod border {
    use super::{Pixels, px};

    /// Standard 1 logical pixel border for structural dividers and cards.
    pub(crate) const STANDARD: Pixels = px(1.);
    /// Accent or status emphasis border (2px), e.g. focus rings and left-edge rails.
    pub(crate) const EMPHASIS: Pixels = px(2.);

    /// Thickness of each of the two tones of an etched separator.
    pub(crate) const ETCHED_LINE: Pixels = px(1.0);

    /// True 1-device-pixel hairline for the current display scale factor.
    ///
    /// At 2x Retina returns `0.5px` (1 physical pixel); at 1x returns `1.0px`.
    /// Clamps invalid or sub-1x scale factors to `1.0`.
    #[must_use]
    pub(crate) fn hairline(scale_factor: f32) -> Pixels {
        let scale = if scale_factor.is_finite() && scale_factor >= 1.0 {
            scale_factor
        } else {
            1.0
        };
        px(1.0 / scale)
    }
}

/// Consistent icon sizes aligned to the 16/20px Lucide grid.
pub(crate) mod icon {
    use super::{Pixels, px};

    /// Micro inline glyphs: disclosure chevrons, status dots, badge icons (14px).
    pub(crate) const XS: Pixels = px(14.);
    /// Standard toolbar, sidebar and button icons (16px).
    pub(crate) const SM: Pixels = px(16.);
    /// Prominent card header and empty-state icons (20px).
    pub(crate) const MD: Pixels = px(20.);
    /// Chevrons, the close mark and the other glyphs inside a control a
    /// person clicks (14px). The design draws them at 12; the owner raised
    /// every clicked icon to at least 14 so each reads, and icons on one
    /// line share one size.
    pub(crate) const GLYPH: Pixels = px(14.);
    /// A harness's mark beside its name (13px).
    pub(crate) const HARNESS: Pixels = px(13.);
    /// A filled dot standing in for an icon: the unread mark and the default
    /// status pill mark (6px).
    pub(crate) const DOT: Pixels = px(6.);
}

/// Control heights and pointer hit-area floors.
pub(crate) mod control {
    use super::{Pixels, px};

    /// Unified macOS title row height matching native toolbar proportions.
    pub(crate) const TITLE_ROW: Pixels = px(44.);
    /// Hard desktop pointer hit-area minimum (24x24px, WCAG 2.2 AA).
    pub(crate) const MIN_HIT_AREA: Pixels = px(24.);
    /// Quiet toolbar and chrome icon button size (28x28px).
    pub(crate) const ICON_BUTTON: Pixels = px(28.);
    /// Minimum width for a banner message beside its actions.
    pub(crate) const BANNER_TEXT_MIN: Pixels = px(144.);
    /// Compact secondary/ghost button height (28px).
    pub(crate) const BUTTON_SM: Pixels = px(28.);
    /// Standard primary/form button height (32px).
    pub(crate) const BUTTON_MD: Pixels = px(32.);
    /// Single-line text input height (34px).
    pub(crate) const INPUT_MD: Pixels = px(34.);
    /// A milled key cap beside a label (16px), at least 18 wide.
    pub(crate) const KEY_CAP: Pixels = px(16.);
    pub(crate) const KEY_CAP_MIN_WIDTH: Pixels = px(18.);
    /// Status pill height (22px).
    pub(crate) const PILL_HEIGHT: Pixels = px(22.);
    /// One line of a dense list: sidebar threads, switcher results, menu
    /// items (28px, the density of a code editor's project tree).
    pub(crate) const LIST_ROW: Pixels = px(28.);
    /// The sidebar's fixed row pitch: a 31px thread line and the 2px gap
    /// between lines (33px). Every row of the virtual list has it.
    pub(crate) const SIDEBAR_ROW: Pixels = px(33.);
    /// One nesting level in a tree list: a mark slot ([`super::icon::XS`])
    /// plus the row's gap ([`super::space::SM`]), so a child's mark sits
    /// under its parent's title (22px).
    pub(crate) const TREE_INDENT: Pixels = px(22.);
    /// The bar at the foot of the sidebar (40px).
    pub(crate) const SIDEBAR_FOOTER: Pixels = px(40.);
    /// The widest a shelf row's name gets before it truncates (160px).
    pub(crate) const SHELF_LABEL: Pixels = px(160.);
    /// The harness shelf's body keeps one height across its tabs, so the
    /// composer never jumps when the person changes tab (110px).
    pub(crate) const SHELF_BODY: Pixels = px(110.);
    /// The Pip Meter column beside the models (150px).
    pub(crate) const PIP_COLUMN: Pixels = px(150.);
}

mod regions;

pub(crate) use regions::{bubble, dock, overlay, request_card, shelf, sidebar, sidebar_top};

/// The conversation column: its width, rhythm and the cards inside it.
///
/// Every card in the column (tool, permission, subagent, delegated thread,
/// diff, chart, composer) is one family: [`radius::LG`] outside, content inset
/// by [`CARD_INSET`], and a well inside it rounded concentrically
/// ([`WELL_RADIUS`]).
pub(crate) mod column {
    use super::{Pixels, px, space};

    /// The 720-point reading width and its two gutters.
    pub(crate) const WIDTH: Pixels = px(764.);
    /// Space between the reading column and the edge of the pane.
    pub(crate) const GUTTER: Pixels = super::deck::DOCK_X;
    /// The share of the column a person's message may take (82%).
    pub(crate) const BUBBLE_SHARE: f32 = 0.82;
    /// Widest a person's message grows: its share of the reading width
    /// (590.4 points).
    pub(crate) const BUBBLE: Pixels = px(590.4);
    /// Space under a row of the turn (16px).
    pub(crate) const ROW_GAP: Pixels = space::LG;
    /// Space under a quiet row avcode writes, so a run of them reads as one
    /// group (4px).
    pub(crate) const NOTE_GAP: Pixels = space::XS;
    /// Indent of a quiet row's detail or action under its text: past its
    /// [`super::icon::XS`] icon and the [`space::SM`] gap beside it (22px).
    pub(crate) const NOTE_INDENT: Pixels = px(22.);
    /// Space above the first row (22px).
    pub(crate) const TOP: Pixels = px(22.);

    /// The same gutter as the dock.
    #[must_use]
    pub(crate) fn gutter(_: Pixels) -> Pixels {
        GUTTER
    }
    /// Inset of a card's content from its edge (8px).
    pub(crate) const CARD_INSET: Pixels = space::SM;
    /// Radius of a sunken well inside a card: the card's radius less its
    /// inset, `concentric_radius(radius::LG, CARD_INSET)` (6px).
    pub(crate) const WELL_RADIUS: Pixels = px(6.);
    /// Tallest a terminal output or diff grows before it scrolls (270px).
    pub(crate) const OUTPUT_MAX: Pixels = px(270.);
    /// Wrapped lines visible in a collapsed permission target.
    pub(crate) const TARGET_LINES: usize = 6;
    /// Tallest a permission request's target grows before it scrolls.
    pub(crate) fn target_max() -> Pixels {
        super::typography::CODE_SMALL.line_height * TARGET_LINES as f32
    }
    /// Space above a code block's text that holds its language tag and its
    /// Wrap and Copy controls (34px).
    pub(crate) const CODE_HEADER: Pixels = px(34.);
    /// Widest a code block's language tag grows before it truncates (94px).
    pub(crate) const CODE_TAG_MAX: Pixels = px(94.);
    /// Share of the composer's size limit at which the limit is shown.
    pub(crate) const LIMIT_NOTE_SHARE: f32 = 0.9;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concentric_radius_subtracts_inset_and_floors_at_zero() {
        assert_eq!(concentric_radius(px(14.), px(1.)), px(13.));
        assert_eq!(concentric_radius(px(14.), px(8.)), px(6.));
        assert_eq!(concentric_radius(px(10.), px(10.)), px(0.));
        assert_eq!(concentric_radius(px(8.), px(12.)), px(0.));
        assert_eq!(concentric_radius(px(12.), px(0.)), px(12.));
        assert_eq!(concentric_radius(px(12.), px(-4.)), px(12.));
    }

    #[test]
    fn conversation_wells_nest_in_their_cards() {
        assert_eq!(
            column::WELL_RADIUS,
            concentric_radius(radius::LG, column::CARD_INSET)
        );
        assert_eq!(
            column::target_max(),
            typography::CODE_SMALL.line_height * 6.
        );
        assert_eq!(column::NOTE_INDENT, icon::XS + space::SM);
    }

    #[test]
    fn hairline_scales_to_one_device_pixel_and_guards_invalid_scales() {
        assert_eq!(border::hairline(1.0), px(1.0));
        assert_eq!(border::hairline(2.0), px(0.5));
        assert_eq!(border::hairline(3.0), px(1.0 / 3.0));
        assert_eq!(border::hairline(0.0), px(1.0));
        assert_eq!(border::hairline(-2.0), px(1.0));
        assert_eq!(border::hairline(f32::NAN), px(1.0));
    }

    #[test]
    fn a_tree_level_puts_a_childs_mark_under_its_parents_title() {
        assert_eq!(control::TREE_INDENT, icon::XS + space::SM);
        assert!(control::LIST_ROW >= control::MIN_HIT_AREA);
    }

    #[test]
    fn control_hit_areas_meet_desktop_minimum() {
        assert!(control::ICON_BUTTON >= control::MIN_HIT_AREA);
        assert!(control::BUTTON_SM >= control::MIN_HIT_AREA);
        assert!(control::BUTTON_MD >= control::MIN_HIT_AREA);
        assert!(control::MIN_HIT_AREA >= px(24.));
    }

    #[test]
    fn type_scale_is_monotonically_ordered_with_readable_line_heights() {
        assert!(typography::TITLE.size > typography::HEADING.size);
        assert!(typography::HEADING.size > typography::BODY.size);
        assert!(typography::BODY.size > typography::LABEL.size);
        assert!(typography::LABEL.size > typography::SMALL.size);
        assert!(typography::SMALL.size >= px(12.));
        for style in [
            typography::TITLE,
            typography::HEADING,
            typography::BODY,
            typography::LABEL,
            typography::SMALL,
            typography::CODE,
        ] {
            assert!(style.line_height > style.size);
        }
    }
}

// Dock part: the Decision Deck and the floating dock (handoff 3.2, 4.3, 4.4).

/// The Decision Deck over the composer and the floating dock around it.
pub(crate) mod deck {
    use gpui_kit::{Pixels, px};

    /// A deck card is this much narrower than the composer (5 a side).
    pub(crate) const INSET: Pixels = px(5.);
    /// A deck card's top corners.
    pub(crate) const RADIUS: Pixels = px(18.);
    /// How far a card runs under the composer's top edge.
    pub(crate) const TUCK: Pixels = px(14.);
    /// The peek strip: its padding, gap and the dot in it.
    pub(crate) const PEEK_X: Pixels = px(14.);
    pub(crate) const PEEK_GAP: Pixels = px(6.);
    /// The tucked bar: 42 high, 4 in from the deck's sides, its top
    /// corners, its padding and how far it runs under the composer.
    pub(crate) const BAR: Pixels = px(42.);
    pub(crate) const BAR_INSET: Pixels = px(4.);
    pub(crate) const BAR_RADIUS: Pixels = px(14.);
    pub(crate) const BAR_TOP: Pixels = px(5.);
    pub(crate) const BAR_X: Pixels = px(10.);
    pub(crate) const BAR_TUCK: Pixels = px(12.);
    /// The scrim behind the composer: its height and the share of it where
    /// the paper reaches 80 % and then full strength.
    pub(crate) const SCRIM: Pixels = px(96.);
    pub(crate) const SCRIM_MID: f32 = 0.48;
    pub(crate) const SCRIM_FULL: f32 = 0.82;
    pub(crate) const SCRIM_MID_ALPHA: f32 = 0.8;
    /// The floating dock's side padding and its margin under the composer.
    pub(crate) const DOCK_X: Pixels = px(22.);
    pub(crate) const DOCK_BOTTOM: Pixels = px(14.);
    pub(crate) const AGENT_MARK: Pixels = px(14.);

    // Decision Deck
    pub(crate) const DOCK_WIDTH: Pixels = px(720.);
    pub(crate) const ACTION_HEIGHT: Pixels = px(29.);
    pub(crate) const ACTION_HEIGHT_NARROW: Pixels = px(27.);
    pub(crate) const FILTER_HEIGHT: Pixels = px(24.);
    pub(crate) const AGENT_PITCH: Pixels = px(34.);

    pub(crate) fn dock_width(pane: Pixels) -> Pixels {
        (pane - DOCK_X * 2.).max(px(0.)).min(DOCK_WIDTH)
    }
}

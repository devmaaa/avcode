//! The approved design's measures, region by region: the sidebar, the
//! dock, its shelves and request cards, the person's message and the
//! floating sheets. Views read them from here and never write a size.

/// The floating sheets over the window: the Settings window and the
/// directory navigator.
pub(crate) mod overlay {
    use gpui_kit::{Pixels, px};

    /// Settings: the body's padding and gap, the navigation's.
    pub(crate) const BODY_Y: Pixels = px(14.);
    pub(crate) const BODY_GAP: Pixels = px(10.);
    pub(crate) const NAV_Y: Pixels = px(10.);
    pub(crate) const NAV_GAP: Pixels = px(2.);
    pub(crate) const NAV_LABEL_TOP: Pixels = px(6.);
    /// A provider card: padding 11 13, gap 11, radius 11, its 32 point
    /// tile at radius 8.
    pub(crate) const CARD_Y: Pixels = px(11.);
    pub(crate) const CARD_X: Pixels = px(13.);
    pub(crate) const CARD_GAP: Pixels = px(11.);
    pub(crate) const CARD_RADIUS: Pixels = px(11.);
    pub(crate) const TILE: Pixels = px(32.);
    pub(crate) const TILE_RADIUS: Pixels = px(8.);
    /// A provider's name line (13 / 1.5) and the gap to its version (7px).
    pub(crate) const NAME_LINE: Pixels = px(19.5);
    pub(crate) const NAME_GAP: Pixels = px(7.);
    /// A small state dot beside its word (5.5px) and the gap (5px).
    pub(crate) const DOT: Pixels = px(5.5);
    pub(crate) const DOT_GAP: Pixels = px(5.);
    /// A hairline ring drawn as a shadow (1px).
    pub(crate) const RING: Pixels = px(1.);
    /// The navigator: its top bar's padding and gap, the list's, a row's.
    pub(crate) const TOP_PAD_RIGHT: Pixels = px(10.);
    pub(crate) const TOP_GAP: Pixels = px(6.);
    pub(crate) const LIST_GAP: Pixels = px(1.);
    pub(crate) const ROW_X: Pixels = px(10.);
    pub(crate) const ROW_GAP: Pixels = px(9.);
    pub(crate) const LABEL_BOTTOM: Pixels = px(6.);
    pub(crate) const FINDER_X: Pixels = px(6.);
    /// The New Thread screen: the folder badge, the heading, the line under.
    pub(crate) const BADGE_GAP: Pixels = px(6.);
    pub(crate) const BADGE_X: Pixels = px(10.);
    pub(crate) const HEADING_TOP: Pixels = px(2.);
    pub(crate) const HEADING: Pixels = px(17.);
    pub(crate) const HEADING_DETAIL: Pixels = px(380.);
}

/// A request's card in the Decision Deck: its top block, header, target
/// well and bar.
pub(crate) mod request_card {
    use gpui_kit::{Pixels, px};

    pub(crate) const TOP_Y: Pixels = px(11.);
    pub(crate) const TOP_BOTTOM: Pixels = px(10.);
    pub(crate) const TOP_X: Pixels = px(14.);
    pub(crate) const TOP_GAP: Pixels = px(7.);
    pub(crate) const HEAD_GAP: Pixels = px(7.);
    /// The target well: radius 10, padding 8 and 10.
    pub(crate) const WELL_RADIUS: Pixels = px(10.);
    pub(crate) const WELL_Y: Pixels = px(8.);
    pub(crate) const WELL_X: Pixels = px(10.);
    /// The well's footer (26px), padding 10 before and 6 after.
    pub(crate) const WELL_FOOT: Pixels = px(26.);
    pub(crate) const WELL_FOOT_LEFT: Pixels = px(10.);
    pub(crate) const WELL_FOOT_RIGHT: Pixels = px(6.);
    /// The action bar's padding: 9 above, 12 at the sides, 10 below; gap 6.
    pub(crate) const BAR_TOP: Pixels = px(9.);
    pub(crate) const BAR_X: Pixels = px(12.);
    pub(crate) const BAR_BOTTOM: Pixels = px(10.);
    pub(crate) const BAR_GAP: Pixels = px(6.);
    /// A pager's gap (2px).
    pub(crate) const PAGER_GAP: Pixels = px(2.);
}

/// A shelf of the Constructor Dock, the Decision Deck's front card.
pub(crate) mod shelf {
    use gpui_kit::{Pixels, px};

    /// Inset from the dock's sides (9px: the shelf is 18 narrower).
    pub(crate) const INSET: Pixels = px(9.);
    /// How far the shelf runs under the composer (10px), and the lip of
    /// the shelf left below its content (3px).
    pub(crate) const TUCK: Pixels = px(10.);
    pub(crate) const LIP: Pixels = px(3.);
    pub(crate) const RADIUS: Pixels = px(15.);
    /// The title bar on the chassis (34px) and its padding.
    pub(crate) const BAR: Pixels = px(34.);
    pub(crate) const BAR_PAD_LEFT: Pixels = px(12.);
    pub(crate) const BAR_PAD_RIGHT: Pixels = px(8.);
    /// The list's padding and a row's padding and radius.
    pub(crate) const LIST_Y: Pixels = px(6.);
    pub(crate) const LIST_X: Pixels = px(8.);
    pub(crate) const ROW_Y: Pixels = px(5.);
    pub(crate) const ROW_X: Pixels = px(8.);
    pub(crate) const ROW_RADIUS: Pixels = px(7.);
    /// Tallest a shelf's list grows before it scrolls: six rows (192px).
    pub(crate) const LIST_MAX: Pixels = px(192.);
    /// A model row (26px) and its gap (6px).
    pub(crate) const MODEL_ROW: Pixels = px(26.);
    pub(crate) const MODEL_GAP: Pixels = px(6.);
    /// The widest a model's tag grows before it is shortened (160px).
    pub(crate) const TAG_MAX: Pixels = px(160.);
    /// A model's star (20px, radius 5).
    pub(crate) const PIN: Pixels = px(20.);
    pub(crate) const PIN_RADIUS: Pixels = px(5.);
    /// A group's heading in the list: 6 above it, 2 below.
    pub(crate) const SECTION_TOP: Pixels = px(6.);
    pub(crate) const SECTION_BOTTOM: Pixels = px(2.);
    /// The filter in the tabs' bar: 124 wide, never under 56.
    pub(crate) const FILTER: Pixels = px(124.);
    pub(crate) const FILTER_MIN: Pixels = px(56.);
    /// The gap between the models and the reasoning column (2px).
    pub(crate) const COLUMN_GAP: Pixels = px(2.);
    /// The line under the body for a choice waiting or refused (28px).
    pub(crate) const NOTICE: Pixels = px(28.);
    /// A permission mode's name column (94px).
    pub(crate) const MODE_LABEL: Pixels = px(94.);
    /// The harness tabs: bar padding, a tab (24px), its padding and radius.
    pub(crate) const TABS_PAD_LEFT: Pixels = px(6.);
    pub(crate) const TABS_PAD_RIGHT: Pixels = px(7.);
    pub(crate) const TAB: Pixels = px(24.);
    pub(crate) const TAB_PAD: Pixels = px(8.);
    pub(crate) const TAB_RADIUS: Pixels = px(6.5);
    /// The models and reasoning columns' padding.
    pub(crate) const MODELS_Y: Pixels = px(5.);
    pub(crate) const MODELS_X: Pixels = px(6.);
    /// A reasoning level's row (24px), its padding and radius.
    pub(crate) const EFFORT_ROW: Pixels = px(24.);
    pub(crate) const EFFORT_PAD: Pixels = px(7.);
    pub(crate) const EFFORT_RADIUS: Pixels = px(6.);
    /// The harness's status line under the shelf (30px).
    pub(crate) const STATUS: Pixels = px(30.);
    /// The gaps: model rows (1px), tabs and reasoning rows (2px), a tab's
    /// icon and word and the status line (5px), a title and its note
    /// (4px), the footer action (7px).
    pub(crate) const MODELS_GAP: Pixels = px(1.);
    pub(crate) const TABS_GAP: Pixels = px(2.);
    pub(crate) const TAB_GAP: Pixels = px(5.);
    pub(crate) const TITLE_GAP: Pixels = px(4.);
    pub(crate) const FOOT_GAP: Pixels = px(7.);
    /// The footer action (32px) and its padding.
    pub(crate) const FOOT: Pixels = px(32.);
    pub(crate) const FOOT_PAD: Pixels = px(11.);
}

/// The grounded dock: the composer card, its bar and pills.
pub(crate) mod dock {
    use gpui_kit::{Pixels, px};

    /// Space above the dock (6px) and under it (18px, 14 in narrow windows).
    pub(crate) const TOP: Pixels = px(6.);
    pub(crate) const BOTTOM: Pixels = px(18.);
    pub(crate) const BOTTOM_NARROW: Pixels = px(14.);
    /// The composer keeps one line plus the padding around the editor.
    pub(crate) const EDITOR_TOP: Pixels = px(11.);
    pub(crate) const EDITOR_X: Pixels = px(13.);
    pub(crate) const EDITOR_BOTTOM: Pixels = px(7.);
    /// The editor's line (13.5 / 1.5) and the initial field height.
    pub(crate) const EDITOR_LINE: Pixels = px(20.25);
    pub(crate) const EDITOR_MIN: Pixels = px(24.);
    /// The bar's padding: 8 above, 10 at the sides, 9 below; gap 6.
    pub(crate) const BAR_TOP: Pixels = px(8.);
    pub(crate) const BAR_X: Pixels = px(10.);
    pub(crate) const BAR_BOTTOM: Pixels = px(9.);
    pub(crate) const BAR_GAP: Pixels = px(6.);
    /// On a dock up to 520 wide: 7 above, 8 at the sides and below; gap 5.
    pub(crate) const BAR_TOP_NARROW: Pixels = px(7.);
    pub(crate) const BAR_X_NARROW: Pixels = px(8.);
    pub(crate) const BAR_BOTTOM_NARROW: Pixels = px(8.);
    pub(crate) const BAR_GAP_NARROW: Pixels = px(5.);
    /// A pill's left padding before its icon (7.5px) and its gap (5.5px).
    pub(crate) const PILL_PAD_LEFT: Pixels = px(7.5);
    pub(crate) const PILL_GAP: Pixels = px(5.5);
    /// The hairline between a pill's label and its detail (1 wide, 11
    /// tall, 1 of space on each side).
    pub(crate) const DIVIDER: Pixels = px(11.);
    pub(crate) const DIVIDER_WIDTH: Pixels = px(1.);
    /// Send's padding: 10 before the word, 8 after the arrow.
    pub(crate) const SEND_PAD_LEFT: Pixels = px(10.);
    pub(crate) const SEND_PAD_RIGHT: Pixels = px(8.);
    /// A disabled control's strength (34%).
    pub(crate) const DISABLED: f32 = 0.34;
}

/// The person's message: a calm chassis bubble with one tucked corner.
pub(crate) mod bubble {
    use gpui_kit::{Pixels, px};

    pub(crate) const PAD_X: Pixels = px(14.);
    pub(crate) const PAD_Y: Pixels = px(10.);
    pub(crate) const RADIUS: Pixels = px(15.);
    /// The corner under the person's side (4px).
    pub(crate) const TAIL: Pixels = px(4.);
}

/// The sidebar's top: New thread, the search well and the list's header.
pub(crate) mod sidebar_top {
    use gpui_kit::{Pixels, px};

    pub(crate) const PAD_TOP: Pixels = px(9.);
    pub(crate) const PAD_BOTTOM: Pixels = px(10.);
    pub(crate) const PAD_X: Pixels = px(10.);
    pub(crate) const GAP: Pixels = px(7.);
    /// The space between a button's icon, words and key cap (5.5px).
    pub(crate) const CONTENT_GAP: Pixels = px(5.5);
    pub(crate) const SEARCH: Pixels = px(30.);
    pub(crate) const SEARCH_RADIUS: Pixels = px(8.5);
    pub(crate) const SEARCH_PAD_LEFT: Pixels = px(9.);
    pub(crate) const SEARCH_PAD_RIGHT: Pixels = px(8.);
    pub(crate) const SEARCH_GAP: Pixels = px(6.);
    pub(crate) const HEADER_PAD_LEFT: Pixels = px(15.);
    pub(crate) const HEADER_PAD_RIGHT: Pixels = px(10.);
    pub(crate) const HEADER_PAD_TOP: Pixels = px(6.);
    pub(crate) const HEADER_PAD_BOTTOM: Pixels = px(2.);
    /// The footer's Settings button radius (7.5px).
    pub(crate) const FOOTER_RADIUS: Pixels = px(7.5);
    /// The footer's padding at the sides (10px).
    pub(crate) const FOOTER_PAD: Pixels = px(10.);
}

/// The sidebar's rows and their nesting, at the design's measures.
pub(crate) mod sidebar {
    use gpui_kit::{Pixels, px};

    /// Space between the sidebar's edge and a row (9px).
    pub(crate) const BLOCK_PAD: Pixels = px(9.);
    /// Where the folder guide stands: the block padding and 13 more (22px).
    pub(crate) const GUIDE_X: Pixels = px(22.);
    /// Space between the folder guide and its rows (9px).
    pub(crate) const GUIDE_GAP: Pixels = px(9.);
    /// One nesting level of child threads (20px).
    pub(crate) const CHILD_INDENT: Pixels = px(20.);
    /// A root thread's line (31px), its radius, padding and gap.
    pub(crate) const THREAD: Pixels = px(31.);
    pub(crate) const THREAD_RADIUS: Pixels = px(8.);
    pub(crate) const THREAD_PAD: Pixels = px(7.);
    pub(crate) const THREAD_GAP: Pixels = px(7.);
    /// A child thread's line (28px), its radius, left padding and gap.
    pub(crate) const CHILD: Pixels = px(28.);
    pub(crate) const CHILD_RADIUS: Pixels = px(7.5);
    pub(crate) const CHILD_PAD_LEFT: Pixels = px(6.);
    pub(crate) const CHILD_GAP: Pixels = px(6.);
    /// A working folder's header (27px), its radius, padding and gap.
    pub(crate) const FOLDER: Pixels = px(27.);
    pub(crate) const FOLDER_RADIUS: Pixels = px(7.);
    pub(crate) const FOLDER_PAD: Pixels = px(6.);
    pub(crate) const FOLDER_GAP: Pixels = px(6.);
    /// The vertical rhythm of a folder's block: 2 above the first block's
    /// header, 8 above any other, 10 under a block before the 2 point seam,
    /// 4 between a header and its first thread, 2 between root threads,
    /// and 2 above and 4 below a parent's children (none between them, so
    /// their connectors meet end to end).
    pub(crate) const BLOCK_TOP_FIRST: Pixels = px(2.);
    pub(crate) const BLOCK_TOP: Pixels = px(8.);
    pub(crate) const BLOCK_END: Pixels = px(10.);
    pub(crate) const SEAM: Pixels = px(2.);
    pub(crate) const HEADER_BELOW: Pixels = px(4.);
    pub(crate) const ROW_GAP: Pixels = px(2.);
    pub(crate) const KIDS_TOP: Pixels = px(2.);
    pub(crate) const KIDS_BOTTOM: Pixels = px(4.);
}

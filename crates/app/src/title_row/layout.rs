//! Pure layout, traffic-light clearance and breadcrumb truncation decisions
//! for the unified top title row.

use gpui_kit::{Pixels, px};

use crate::theme::scale::{control, space};

/// Horizontal offset of macOS traffic lights from the window's left edge.
pub(crate) const TRAFFIC_LIGHT_X: Pixels = px(14.);
/// Vertical offset of macOS traffic lights from the window's top edge.
///
/// AppKit's buttons are 14 points tall, so `15 + 14 + 15` centres them in the
/// 44 point [`control::TITLE_ROW`]. Only a live window confirms it.
pub(crate) const TRAFFIC_LIGHT_Y: Pixels = px(15.);

/// Space between the sidebar toggle and the sidebar's rail (10px).
pub(crate) const SIDEBAR_TOGGLE_INSET: Pixels = px(10.);

/// Left clearance reserved for macOS traffic lights (`14px` margin + `60px`
/// button cluster + `6px` gap before the first control).
pub(crate) const TRAFFIC_LIGHT_INSET: Pixels = px(80.);
/// Left edge inset when traffic lights are absent (macOS full screen or other OS).
pub(crate) const FULLSCREEN_LEFT_INSET: Pixels = space::MD;

/// Width of each icon button at the right of the title row.
pub(crate) const ROW_BUTTON_SIZE: Pixels = control::ICON_BUTTON;

/// Size of the app mark beside the name, the mark's own 23 by 13 shape scaled
/// to sit on the label's cap height.
pub(crate) const BRAND_MARK_WIDTH: Pixels = px(17.);
pub(crate) const BRAND_MARK_HEIGHT: Pixels = px(10.);
/// Gap between the mark and the name, tighter than the spacing scale's
/// smallest group gap because the two read as one word.
pub(crate) const BRAND_GAP: Pixels = px(5.);
/// The word beside the mark. The mark already reads "AV", so together they
/// spell the app's name.
pub(crate) const BRAND_WORD: &str = "code";
/// Height of the hairline rules that separate groups in the row.
pub(crate) const RULE_HEIGHT: Pixels = px(14.);

/// Minimum width past the left inset needed to show the brand word beside the
/// mark, sidebar toggle and back/forward buttons inside the sidebar segment.
const BRAND_TEXT_MIN_CONTENT: Pixels = px(150.);
/// Minimum window width to keep the brand word when the sidebar is hidden.
const HIDDEN_BRAND_MIN_WINDOW: Pixels = px(580.);
/// Width reserved for the left cluster (toggle + brand + back/forward) when the
/// sidebar is hidden, excluding the traffic-light inset.
const HIDDEN_CLUSTER_WITH_BRAND: Pixels = px(150.);
const HIDDEN_CLUSTER_COMPACT: Pixels = px(114.);
/// Minimum remaining breadcrumb width required to show both working folder and title.
const FOLDER_MIN_BREADCRUMB: Pixels = px(180.);
const FOLDER_SHARE: f32 = 0.24;
const FOLDER_MAX_WIDTH: Pixels = px(140.);
/// Minimum main-column width to display secondary thread actions beside panel toggles.
const SECONDARY_ACTIONS_MIN_MAIN: Pixels = px(350.);

/// Inputs for [`compute_layout`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayoutInput {
    pub(crate) window_width: Pixels,
    pub(crate) sidebar_visible: bool,
    pub(crate) sidebar_width: Pixels,
    pub(crate) macos: bool,
    pub(crate) fullscreen: bool,
    pub(crate) has_folder: bool,
    pub(crate) right_controls_count: usize,
}

/// Pure pixel and visibility decisions for one render pass of the title row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TitleRowLayout {
    pub(crate) left_inset: Pixels,
    pub(crate) sidebar_segment_width: Option<Pixels>,
    pub(crate) show_brand_text: bool,
    pub(crate) show_folder: bool,
    pub(crate) folder_max_width: Pixels,
    pub(crate) show_secondary_actions: bool,
}

/// Compute the leading left inset for the title row's first control.
/// The title bar's side padding: 18, or 14 in windows up to 920 wide.
#[must_use]
pub(crate) fn content_inset(window_width: Pixels) -> Pixels {
    if window_width > crate::theme::PANEL_BREAKPOINT {
        px(18.)
    } else {
        px(14.)
    }
}

#[must_use]
pub(crate) fn left_inset(macos: bool, fullscreen: bool) -> Pixels {
    if macos && !fullscreen {
        TRAFFIC_LIGHT_INSET
    } else {
        FULLSCREEN_LEFT_INSET
    }
}

/// A step through the threads opened in this window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Back,
    Forward,
}

/// The name and tooltip of a history button. A button with nowhere to go
/// says why it is unavailable.
#[must_use]
pub(crate) fn history_label(step: Step, available: bool) -> &'static str {
    match (step, available) {
        (Step::Back, true) => "Back · ⌘[",
        (Step::Back, false) => "Back · no earlier thread in this window",
        (Step::Forward, true) => "Forward · ⌘]",
        (Step::Forward, false) => "Forward · no later thread in this window",
    }
}

/// Derive a concise folder label from a working directory path.
///
/// Keeps the last path segment (e.g. `"/Users/dev/avcode"` -> `"avcode"`),
/// preserving `"/"` for the filesystem root and returning `None` for blank paths.
#[must_use]
pub(crate) fn folder_display_name(working_directory: Option<&str>) -> Option<String> {
    let raw = working_directory?.trim();
    if raw.is_empty() {
        return None;
    }
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Some("/".to_owned());
    }
    let leaf = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or(trimmed);
    Some(leaf.to_owned())
}

/// Compute layout budgets and responsive visibility for the unified title row.
#[must_use]
pub(crate) fn compute_layout(input: LayoutInput) -> TitleRowLayout {
    let inset = left_inset(input.macos, input.fullscreen);
    let sidebar_segment_width = input.sidebar_visible.then_some(input.sidebar_width);

    let show_brand_text = if input.sidebar_visible {
        input.sidebar_width - inset >= BRAND_TEXT_MIN_CONTENT
    } else {
        input.window_width >= HIDDEN_BRAND_MIN_WINDOW
    };

    let main_width = if input.sidebar_visible {
        (input.window_width - input.sidebar_width).max(px(0.))
    } else {
        let cluster = if show_brand_text {
            HIDDEN_CLUSTER_WITH_BRAND
        } else {
            HIDDEN_CLUSTER_COMPACT
        };
        (input.window_width - inset - cluster - space::LG).max(px(0.))
    };

    let show_secondary_actions = main_width >= SECONDARY_ACTIONS_MIN_MAIN;
    let controls_width = right_cluster_width(input.right_controls_count);
    let breadcrumb_budget = (main_width - controls_width - space::XL).max(px(0.));
    let show_folder = input.has_folder && breadcrumb_budget >= FOLDER_MIN_BREADCRUMB;
    let folder_max_width = if show_folder {
        (breadcrumb_budget * FOLDER_SHARE).min(FOLDER_MAX_WIDTH)
    } else {
        px(0.)
    };

    TitleRowLayout {
        left_inset: inset,
        sidebar_segment_width,
        show_brand_text,
        show_folder,
        folder_max_width,
        show_secondary_actions,
    }
}

fn right_cluster_width(count: usize) -> Pixels {
    if count == 0 {
        return px(0.);
    }
    let buttons = f32::from(ROW_BUTTON_SIZE) * count as f32;
    let gaps = f32::from(space::XS) * count.saturating_sub(1) as f32;
    px(buttons + gaps) + space::SM
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_history_buttons_say_why() {
        assert_eq!(history_label(Step::Back, true), "Back · ⌘[");
        assert!(history_label(Step::Back, false).contains("no earlier thread"));
        assert!(history_label(Step::Forward, false).contains("no later thread"));
    }

    #[test]
    fn fullscreen_and_non_macos_hide_traffic_light_gap() {
        assert_eq!(left_inset(true, false), TRAFFIC_LIGHT_INSET);
        assert_eq!(left_inset(true, true), FULLSCREEN_LEFT_INSET);
        assert_eq!(left_inset(false, false), FULLSCREEN_LEFT_INSET);
        assert_eq!(left_inset(false, true), FULLSCREEN_LEFT_INSET);
    }

    #[test]
    fn folder_display_name_extracts_clean_leaf() {
        assert_eq!(
            folder_display_name(Some("/Users/dev/avcode")).as_deref(),
            Some("avcode")
        );
        assert_eq!(
            folder_display_name(Some("/Projects/Operations/weekly-reports/")).as_deref(),
            Some("weekly-reports")
        );
        assert_eq!(folder_display_name(Some("/")).as_deref(), Some("/"));
        assert_eq!(folder_display_name(Some("   ")), None);
        assert_eq!(folder_display_name(None), None);
    }

    #[test]
    fn minimum_window_width_with_compact_sidebar_keeps_brand_and_folder() {
        let layout = compute_layout(LayoutInput {
            window_width: px(670.),
            sidebar_visible: true,
            sidebar_width: px(254.),
            macos: true,
            fullscreen: false,
            has_folder: true,
            right_controls_count: 4,
        });
        assert_eq!(layout.left_inset, TRAFFIC_LIGHT_INSET);
        assert_eq!(layout.sidebar_segment_width, Some(px(254.)));
        assert!(layout.show_brand_text);
        assert!(layout.show_folder);
        assert_eq!(layout.folder_max_width, px(260.) * FOLDER_SHARE);
        assert!(layout.show_secondary_actions);
    }

    #[test]
    fn hidden_sidebar_at_minimum_width_keeps_breadcrumb_and_controls_unclipped() {
        let layout = compute_layout(LayoutInput {
            window_width: px(670.),
            sidebar_visible: false,
            sidebar_width: px(254.),
            macos: true,
            fullscreen: false,
            has_folder: true,
            right_controls_count: 4,
        });
        assert_eq!(layout.sidebar_segment_width, None);
        assert!(layout.show_brand_text);
        assert!(layout.show_folder);
        assert!(layout.folder_max_width < px(80.));
    }

    #[test]
    fn very_narrow_sidebar_collapses_wordmark_before_crowding_controls() {
        let layout = compute_layout(LayoutInput {
            window_width: px(670.),
            sidebar_visible: true,
            sidebar_width: px(210.),
            macos: true,
            fullscreen: false,
            has_folder: true,
            right_controls_count: 3,
        });
        assert!(!layout.show_brand_text);
    }

    #[test]
    fn wide_window_caps_folder_width_so_thread_title_keeps_priority() {
        let layout = compute_layout(LayoutInput {
            window_width: px(1440.),
            sidebar_visible: true,
            sidebar_width: px(280.),
            macos: true,
            fullscreen: false,
            has_folder: true,
            right_controls_count: 4,
        });
        assert_eq!(layout.folder_max_width, FOLDER_MAX_WIDTH);
        assert!(ROW_BUTTON_SIZE >= control::MIN_HIT_AREA);
    }
}

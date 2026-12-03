//! The space between independently drawn top-level blocks. These are
//! gpui-base's heading and rule margins, expressed as one inter-block gap.
//! The off-screen stream check compares this with a cold TextView.

use gpui_kit::{Pixels, px};

use super::stream::Kind;

#[derive(Default)]
pub(super) struct Prior {
    block: Option<Kind>,
    visible: Option<Kind>,
}

impl Prior {
    pub(super) fn before(&mut self, next: Kind, font: Pixels, paragraph: Pixels) -> Pixels {
        let block = self.block.replace(next);
        if matches!(next, Kind::Continuation | Kind::TableRows) {
            self.visible = Some(next);
            return px(0.);
        }
        let bottom = match block {
            None | Some(Kind::Hidden | Kind::FenceStart | Kind::FenceMiddle) => px(0.),
            Some(Kind::Heading(level)) => font * heading(level).0 * 0.35,
            Some(Kind::Rule) => font * 1.6,
            _ => paragraph,
        };
        if next == Kind::Hidden {
            return bottom;
        }
        let visible = self.visible.replace(next);
        let above = match (visible, next) {
            (None, _) => px(0.),
            (Some(Kind::Heading(_)), Kind::Heading(level)) => font * heading(level).0 * 0.25,
            (_, Kind::Heading(level)) => {
                let (scale, section) = heading(level);
                (font * scale * section - visible_bottom(visible, font, paragraph)).max(px(0.))
            }
            (_, Kind::Rule) => (font * 1.6 - visible_bottom(visible, font, paragraph)).max(px(0.)),
            _ => px(0.),
        };
        bottom + above
    }
}

fn visible_bottom(visible: Option<Kind>, font: Pixels, paragraph: Pixels) -> Pixels {
    match visible {
        Some(Kind::Heading(level)) => font * heading(level).0 * 0.35,
        Some(Kind::Rule) => font * 1.6,
        _ => paragraph,
    }
}

fn heading(level: u8) -> (f32, f32) {
    match level {
        1 => (1.8, 1.1),
        2 => (4. / 3., 1.6),
        3 => (17. / 15., 1.4),
        4 => (1., 1.4),
        5 => (14. / 15., 1.4),
        _ => (13. / 15., 1.4),
    }
}

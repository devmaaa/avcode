//! The one way an exact value the person approves or answers with is drawn
//! outside the row review: its review spelling with look-alikes underlined
//! (`permission::value::ValueLine` decides both).

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use crate::permission::value::ValueLine;

pub(crate) fn text(line: &ValueLine) -> impl IntoElement {
    #[cfg(feature = "snapshots")]
    DRAWN.with_borrow_mut(|drawn| {
        if let Some(drawn) = drawn {
            drawn.push((line.text.clone(), line.marks.len()));
        }
    });
    let underline = HighlightStyle {
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        ..HighlightStyle::default()
    };
    StyledText::new(line.text.clone())
        .with_highlights(line.marks.iter().map(|range| (range.clone(), underline)))
        .test_text(line.text.clone())
}

#[cfg(feature = "snapshots")]
thread_local! {
    static DRAWN: std::cell::RefCell<Option<Vec<(String, usize)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Start recording each drawn value line with its underlined span count.
#[cfg(feature = "snapshots")]
pub(crate) fn record() {
    DRAWN.with_borrow_mut(|drawn| *drawn = Some(Vec::new()));
}

#[cfg(feature = "snapshots")]
pub(crate) fn take() -> Vec<(String, usize)> {
    DRAWN.with_borrow_mut(Option::take).unwrap_or_default()
}

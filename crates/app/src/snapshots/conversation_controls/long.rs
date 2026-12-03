//! Off-screen case for reading a long message in place, part by part.

use std::fmt::Write as _;

use avcode_events::{StopReason, ThreadEvent};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use crate::snapshots::{Fixture, Result, thread_setup::timeline};

/// Later and Last reach the end of a long reply, and Find opens the part
/// that holds its result.
pub(super) fn parts() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(900.), px(640.)),
        ThemeMode::Light,
    )?;
    let mut reply = format!("Opening with {}\n", "a".repeat(4_000));
    for line in 0..1_000 {
        let _ = writeln!(reply, "Line {line} of the build log.");
    }
    reply.push_str("The conclusion is the closing-marker.\n");
    let count = crate::markdown::snapshot_part_count(&reply);
    // A term split between two parts of one long line and one only in a
    // link's destination are not drawn, so Find counts neither; an HTML
    // comment is drawn as written, so Find counts it.
    let hidden = format!(
        "{}split-term{}\nSee [the docs](https://hidden-term.test).\n<!-- comment-term -->\n",
        "c".repeat(24 * 1024 - 4),
        "d".repeat(24 * 1024)
    );
    timeline::apply(
        &mut fixture,
        vec![
            ThreadEvent::UserMessage {
                text: "Show the whole build log.".into(),
            },
            ThreadEvent::MessageChunk { text: reply },
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Completed,
                detail: None,
            },
        ],
    )?;
    fixture.frame()?;
    showing(&mut fixture, 1, count)?;
    fixture.click("later-part")?;
    fixture.frame()?;
    showing(&mut fixture, 2, count)?;
    fixture.click("last-part")?;
    fixture.frame()?;
    showing(&mut fixture, count, count)?;
    fixture.click("first-part")?;
    fixture.frame()?;
    showing(&mut fixture, 1, count)?;
    fixture.window(|window, cx| window.press("cmd-f", cx))?;
    fixture.frame()?;
    fixture.window(|window, cx| window.input("closing-marker", cx))?;
    fixture.wait("the find result", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.conversation.search.count() == "1 of 1")
    })?;
    fixture.frame()?;
    fixture.frame()?;
    showing(&mut fixture, count, count)?;
    let painted = fixture.window(|_, cx| crate::markdown::search_mark::snapshot_painted(cx))?;
    if painted.as_deref() != Some("closing-marker") {
        return Err(format!("Find counted a result it did not highlight: {painted:?}").into());
    }
    fixture.window(|window, cx| window.press("escape", cx))?;
    timeline::apply(
        &mut fixture,
        vec![
            ThreadEvent::UserMessage {
                text: "Show the generated line.".into(),
            },
            ThreadEvent::MessageChunk { text: hidden },
            ThreadEvent::TurnEnd {
                failure: None,
                stop_origin: None,
                reason: StopReason::Completed,
                detail: None,
            },
        ],
    )?;
    fixture.window(|window, cx| window.press("cmd-f", cx))?;
    fixture.frame()?;
    for (term, drawn) in [
        ("split-term", "No matches"),
        ("hidden-term", "No matches"),
        ("comment-term", "1 of 1"),
    ] {
        fixture.window(|window, cx| {
            window.press("cmd-a", cx);
            window.input(term, cx);
        })?;
        fixture.frame()?;
        let found = fixture.read(|view| {
            view.active_tab()
                .map(|tab| tab.conversation.search.count())
                .unwrap_or_default()
        });
        if found != drawn {
            return Err(format!("Find counted {term:?} as {found}, not {drawn}").into());
        }
    }
    fixture.window(|window, cx| window.press("escape", cx))
}

fn showing(fixture: &mut Fixture, part: usize, count: usize) -> Result<()> {
    let id = gpui_kit::SharedString::from(format!("message-part-{part}-of-{count}"));
    if fixture.window(|window, _| {
        window
            .try_find(id.clone())
            .is_some_and(|footer| footer.visible())
    })? {
        Ok(())
    } else {
        Err(format!("the long reply did not show part {part} of {count}").into())
    }
}

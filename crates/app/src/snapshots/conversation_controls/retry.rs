//! Retry sends a turn's prompt again through the real button and leaves a
//! draft that holds the same words alone, whether its receipt finds the
//! thread loaded or evicted.

use avcode_events::{EngineEvent, StopReason, ThreadEvent, ThreadId, TurnFailure};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use super::{Fixture, Result};

const PROMPT: &str = "Run the checks";

pub(super) fn keeps_an_identical_draft() -> Result<()> {
    for evicted in [false, true] {
        let mut fixture = Fixture::new(
            "markdown-tour",
            0.,
            size(px(670.), px(440.)),
            ThemeMode::Light,
        )?;
        let other = evicted
            .then(|| -> Result<ThreadId> {
                let first = active(&mut fixture)?;
                let other = fixture.start("markdown-tour", None)?;
                fixture.open(&first)?;
                Ok(other)
            })
            .transpose()?;
        let thread = active(&mut fixture)?;
        failed_before_start(&mut fixture, &thread)?;
        fixture.window(|window, cx| window.input(PROMPT, cx))?;
        fixture.frame()?;
        fixture.click(("retry-turn", 1usize))?;
        // The receipt is not read before the next frame: move away and drop
        // the copy first, as eviction would.
        if let Some(other) = &other {
            fixture.update(|view, window, cx| {
                view.select_thread(other, window, cx);
                view.snapshot_evict(&thread, cx);
            })?;
            fixture.wait("the evicted thread's receipt", |view| {
                !view.snapshot_submission_waits(&thread)
            })?;
            let draft = fixture.read(|view| view.snapshot_saved_draft(&thread));
            if draft != PROMPT {
                return Err(format!("the receipt cleared an evicted draft: {draft:?}").into());
            }
        } else {
            fixture.wait("the retry's receipt", |view| {
                view.active_tab()
                    .is_some_and(|tab| !tab.sending() && tab.copy.borrow().items().len() > 2)
            })?;
            let input = fixture.read(|view| view.snapshot_composer());
            let draft = fixture.window(|_, cx| input.read(cx).value().to_string())?;
            if draft != PROMPT {
                return Err(format!("the receipt cleared the typed draft: {draft:?}").into());
            }
        }
    }
    Ok(())
}

fn active(fixture: &mut Fixture) -> Result<ThreadId> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or_else(|| "no open thread".into())
}

/// A turn the engine could not start: the one case with one-click Retry.
fn failed_before_start(fixture: &mut Fixture, thread: &ThreadId) -> Result<()> {
    let events = [
        ThreadEvent::UserMessage {
            text: PROMPT.into(),
        },
        ThreadEvent::TurnEnd {
            reason: StopReason::Failed,
            failure: Some(TurnFailure::DiscoveryStale),
            detail: Some("The harness changed since it was checked.".into()),
            stop_origin: None,
        },
    ];
    let next = fixture.read(|view| {
        view.active_tab()
            .and_then(|tab| tab.copy.borrow().last_seq())
            .map_or(avcode_events::Seq::FIRST, avcode_events::Seq::next)
    });
    fixture.update(|view, window, cx| {
        let entries = events
            .into_iter()
            .scan(next, |seq, event| {
                let entry = avcode_events::ThreadLogEntry {
                    seq: *seq,
                    time_ms: 0,
                    event,
                };
                *seq = seq.next();
                Some(EngineEvent::Thread {
                    thread: thread.clone(),
                    entry,
                })
            })
            .collect();
        view.apply_batch(entries, window, cx);
    })?;
    fixture.frame()?;
    Ok(())
}

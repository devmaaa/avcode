use gpui_kit::component::ThemeMode;
use gpui_kit::{ListOffset, px, size};

use super::{Case, chunk, end, feed, history, key, list, prompt, wheel};
use crate::snapshots::{Fixture, Result, measure::report::Samples, scenes};

const MARKDOWN: &str = concat!(
    "### Replay guarantees\n\n",
    "The **recorded sequence** has a stable position. Review these checks:\n\n",
    "- Retry the last entry\n- Check the archive\n- Compare both results\n\n",
    "| Stage | Rows |\n| --- | ---: |\n| Before | 120 |\n| After | 128 |\n\n",
    "```rust\nfn replay(entries: &[Entry]) -> bool {\n",
    "    entries.windows(2).all(|pair| pair[0].seq < pair[1].seq)\n",
    "}\n```\n\n"
);

pub(super) fn stream(fixture: &mut Fixture, case: Case, samples: &mut Samples) -> Result<()> {
    feed(fixture, history::turns())?;
    fixture.frame()?;
    let list = list(fixture)?;
    if matches!(case, Case::Reading) {
        list.scroll_to(ListOffset {
            item_ix: 1_000,
            offset_in_item: px(4.),
        });
        fixture.frame()?;
    }
    let anchor = list.logical_scroll_top();
    feed(
        fixture,
        [prompt("Explain how we replay the recorded sequence.")],
    )?;
    let text = MARKDOWN.repeat(10);
    let phase = if matches!(case, Case::Reading) {
        "offscreen-stream"
    } else {
        "stream"
    };
    for part in text.as_bytes().chunks(48) {
        samples.frame(fixture, phase, |fixture| {
            feed(fixture, [chunk(std::str::from_utf8(part)?)])?;
            if matches!(case, Case::Typing) {
                key(fixture, "x", true)?;
            }
            Ok(())
        })?;
    }
    if fixture.read(scenes::answer_len) != text.len() {
        return Err("the answer did not receive every chunk".into());
    }
    if matches!(case, Case::Typing) {
        let editor = fixture.read(|view| view.snapshot_composer());
        let typed = fixture.window(|_, cx| editor.read(cx).value().len())?;
        if typed != text.len().div_ceil(48) {
            return Err("the composer missed keystrokes during streaming".into());
        }
    }
    if matches!(case, Case::Reading) {
        if list.is_following_tail() || list.logical_scroll_top() != anchor {
            return Err("the reading position moved during streaming".into());
        }
    } else if !list.is_following_tail() {
        return Err("stream did not follow the tail".into());
    }
    samples.picture(fixture)?;
    samples.frame(fixture, "settle", |fixture| feed(fixture, [end()]))
}

pub(super) fn oversized(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    let fence = format!(
        "```rust\n{}```\n",
        "let record = load_record();\n".repeat(39_000)
    );
    let token = "x".repeat(100_000);
    for (phase, source) in [("fence", fence), ("token", token)] {
        feed(fixture, [prompt("Show the complete text.")])?;
        let chunk_size = source.len().div_ceil(48);
        for bytes in source.as_bytes().chunks(chunk_size) {
            samples.frame(fixture, phase, |fixture| {
                feed(fixture, [chunk(std::str::from_utf8(bytes)?)])
            })?;
        }
        if fixture.read(scenes::answer_len) != source.len() {
            return Err("the oversized answer lost some of its source".into());
        }
        samples.frame(fixture, "settle", |fixture| feed(fixture, [end()]))?;
        for step in 0..24 {
            let delta = if step < 12 { 72. } else { -72. };
            samples.frame(fixture, "scroll", |fixture| {
                wheel(fixture, "conversation", delta)
            })?;
        }
    }
    samples.picture(fixture)
}

pub(super) fn charts(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    let chart = r#"{"kind":"bar","title":"Replay duration","labels":["One","Two","Three"],"series":[{"name":"Before","values":[12,16,19]},{"name":"After","values":[8,9,10]}]}"#;
    feed(fixture, [prompt("Show the ten comparisons.")])?;
    for index in 0..10 {
        let chart = chart.replace("Replay duration", &format!("Replay duration {index}"));
        samples.frame(fixture, "append-chart", |fixture| {
            feed(fixture, [chunk(format!("```chart\n{chart}\n```\n\n"))])
        })?;
    }
    samples.frame(fixture, "settle", |fixture| feed(fixture, [end()]))?;
    for step in 0..90 {
        let delta = if step < 45 { 64. } else { -64. };
        samples.frame(fixture, "scroll", |fixture| {
            wheel(fixture, "conversation", delta)
        })?;
    }
    samples.picture(fixture)
}

pub(super) fn check_reading_work() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    feed(&mut fixture, history::turns().take(300))?;
    fixture.frame()?;
    let list = list(&mut fixture)?;
    list.scroll_to(ListOffset {
        item_ix: 10,
        offset_in_item: px(4.),
    });
    crate::snapshots::thread_setup::timeline::apply_at(
        &mut fixture,
        vec![prompt("Review the checks.")],
        u64::MAX,
    )?;
    fixture.frame()?;
    feed(&mut fixture, [chunk("First off-screen chunk.")])?;
    if !fixture.read(crate::view::WorkspaceView::snapshot_engine_frame_queued) {
        return Err("the first off-screen chunk did not request a repaint".into());
    }
    fixture.frame()?;
    fixture.frame()?;
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.conversation.new_reply.get())
    }) {
        return Err("the first off-screen chunk did not set New reply".into());
    }
    // The window also schedules frames for GPUI controls on an idle stream.
    // Read the engine event scheduler before delivering each next frame.
    for _ in 0..8 {
        feed(&mut fixture, [chunk(" Next chunk.")])?;
        if fixture.read(crate::view::WorkspaceView::snapshot_engine_frame_queued) {
            return Err("an off-screen chunk requested an engine repaint".into());
        }
        fixture.window(|window, cx| window.simulate_next_frame(cx))?;
    }
    if fixture.read(scenes::answer_len)
        != "First off-screen chunk.".len() + 8 * " Next chunk.".len()
    {
        return Err("the deferred stream lost answer text".into());
    }
    fixture.click("jump-latest")?;
    fixture.frame()?;
    if !list.is_following_tail() {
        return Err("Jump latest did not reveal the accumulated stream".into());
    }
    Ok(())
}

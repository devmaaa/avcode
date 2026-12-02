mod cases;
mod real_session;
mod report;
mod stress;
pub(crate) mod work;

use std::time::{Duration, Instant};

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ScrollDelta, point, px, size};

use super::{Fixture, Result, diffs, exercise, scenes};

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    match args.next().as_deref() {
        None => report::run(None),
        Some("case") => report::run(Some(&args.next().ok_or("name a measurement case")?)),
        Some("worker") => report::worker(args),
        Some("checks") => checks(),
        Some("check-work") => cases::check_work(),
        Some("check-history-window") => cases::check_history(),
        Some("stress") => stress::run(args),
        Some("real-convert") => real_session::convert(args),
        Some("real-session") => real_session::run(args),
        Some("real-worker") => real_session::worker(args),
        Some(_) => Err(
            "usage: measure [case NAME|checks|check-work|check-history-window|stress CASE|real-convert SOURCE DATA_NAME|real-session DATA_FOLDER [CASE]]"
                .into(),
        ),
    }
}

fn checks() -> Result<()> {
    diffs::measure()?;
    burst()?;
    streaming_pixels()?;
    streaming_anchor()?;
    scroll()?;
    super::large_messages::measure()?;
    exercise::run()
}

fn burst() -> Result<()> {
    let mut fixture = Fixture::new("burst", 1., size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.prompt("Show me how the replay checks work.")?;
    let mut frames = Vec::new();
    let start = Instant::now();
    let interval = Duration::from_micros(16_667);
    let mut prior = 0;
    let mut distinct = 0;
    let mut next = start;
    loop {
        next += interval;
        let frame = fixture.frame()?;
        let bytes = fixture.read(scenes::answer_len);
        if frame > interval {
            log::info!(
                "burst frame at {bytes} bytes took {:.2} ms",
                frame.as_secs_f64() * 1_000.
            );
        }
        if bytes != prior {
            distinct += 1;
            prior = bytes;
        }
        frames.push(frame);
        if fixture.read(scenes::ended) {
            break;
        }
        if start.elapsed() > Duration::from_secs(8) {
            return Err("burst did not finish".into());
        }
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    let still_following = fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.list.is_following_tail())
    });
    if !still_following || prior < 4_000 {
        return Err("burst did not deliver its answer while following the latest row".into());
    }
    log::info!(
        "burst captured {distinct} changing frames in {:.2}s, final answer {prior} bytes",
        start.elapsed().as_secs_f64()
    );
    summary("burst CPU frame", &mut frames);
    Ok(())
}

fn streaming_pixels() -> Result<()> {
    let mut fixture = Fixture::new("burst", 1., size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.prompt("Show me how the replay checks work.")?;
    let mut samples = Vec::new();
    for offset in [1_200, 1_800, 2_400, 3_000, 3_600, 4_200, 4_800, 5_200] {
        fixture.wait("next streamed checkpoint", |view| {
            scenes::answer_len(view) >= offset
        })?;
        fixture.frame()?;
        let started = Instant::now();
        let image = fixture.cx.capture_screenshot(fixture.window.into())?;
        samples.push(started.elapsed());
        let (width, height) = image.dimensions();
        let mut colored = 0;
        let ink = image
            .enumerate_pixels()
            .filter(|&(x, y, color)| {
                let in_answer =
                    x > width / 4 && x < width * 4 / 5 && y > height / 4 && y < height * 4 / 5;
                let [red, green, blue, _] = color.0;
                let darkest = red.min(green).min(blue);
                let lightest = red.max(green).max(blue);
                if in_answer && darkest < 140 && lightest - darkest > 35 {
                    colored += 1;
                }
                in_answer && red < 140 && color[1] < 140 && color[2] < 140
            })
            .count();
        if ink < 100 {
            return Err(format!("the answer was blank at the {offset}-byte checkpoint").into());
        }
        if cfg!(feature = "highlighting") && colored < 50 {
            return Err(format!("the code lost its colors at the {offset}-byte checkpoint").into());
        }
    }
    summary(
        "Metal capture and readback with visible streamed text",
        &mut samples,
    );
    Ok(())
}

fn streaming_anchor() -> Result<()> {
    let mut fixture = Fixture::new("burst", 1., size(px(1080.), px(760.)), ThemeMode::Light)?;
    fixture.prompt("Show me how the replay checks work.")?;
    fixture.wait("answer to fill the viewport", |view| {
        scenes::answer_len(view) >= 2_000
    })?;
    fixture.window(|window, cx| {
        window.scroll(
            "conversation",
            ScrollDelta::Pixels(point(px(0.), px(500.))),
            cx,
        );
    })?;
    let state = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no thread")?;
    let anchor = state.logical_scroll_top();
    if state.is_following_tail() {
        return Err("scrolling up did not pause following".into());
    }
    fixture.wait("streaming to finish after scrolling up", scenes::ended)?;
    if state.logical_scroll_top() != anchor {
        return Err(format!(
            "streaming moved the scroll anchor from {anchor:?} to {:?}",
            state.logical_scroll_top()
        )
        .into());
    }
    fixture.click("jump-latest")?;
    fixture.frame()?;
    if !state.is_following_tail() {
        return Err("Latest did not resume tail follow after streaming".into());
    }
    log::info!("burst kept its scroll anchor as the remaining chunks arrived");
    Ok(())
}

fn scroll() -> Result<()> {
    let mut fixture = Fixture::new(
        "long-thread",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    scenes::history(&mut fixture)?;
    fixture.frame()?;
    let state = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no thread")?;
    let first = state.logical_scroll_top().item_ix;
    let mut frames = Vec::new();
    let mut observed_max = 0;
    for _ in 0..240 {
        let started = Instant::now();
        fixture.window(|window, cx| {
            window.scroll(
                "conversation",
                ScrollDelta::Pixels(point(px(0.), px(220.))),
                cx,
            );
        })?;
        frames.push(started.elapsed());
        let observed = fixture.window(|window, _| {
            window.find_all("user-bubble").len() + window.find_all("answer-body").len()
        })?;
        observed_max = observed_max.max(observed);
    }
    let last = state.logical_scroll_top().item_ix;
    log::info!(
        "wheel scroll moved from row {first} to {last} of {} rows",
        state.item_count()
    );
    log::info!("GPUI reported at most {observed_max} observed message rows per wheel step");
    if state.is_following_tail() || last >= first || observed_max == 0 || observed_max >= 50 {
        return Err("wheel scroll did not leave the tail".into());
    }
    summary("wheel input and CPU frames", &mut frames);
    fixture.click("jump-latest")?;
    fixture.frame()?;
    if !state.is_following_tail() {
        return Err("Latest did not re-enable tail follow".into());
    }

    Ok(())
}

pub(super) fn summary(label: &str, frames: &mut [Duration]) {
    frames.sort_unstable();
    let ms = |d: Duration| d.as_secs_f64() * 1_000.;
    let percentile = |p: usize| frames[(frames.len() - 1) * p / 100];
    let over_budget = frames
        .iter()
        .filter(|&&d| d > Duration::from_micros(16_667))
        .count();
    log::info!(
        "{label}: {} samples, median {:.2} ms, p95 {:.2} ms, max {:.2} ms, >16.67 ms {over_budget}",
        frames.len(),
        ms(percentile(50)),
        ms(percentile(95)),
        ms(percentile(100)),
    );
}

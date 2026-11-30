//! One process per case and theme gives macOS a separate resident-memory high-water mark.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use gpui_kit::component::ThemeMode;
use serde_json::{Value, json};

use super::cases::{self, Case};
use super::work;
use crate::snapshots::{Fixture, Result};

const REPEATS: usize = 3;

pub(super) fn run(filter: Option<&str>) -> Result<()> {
    let output = output_dir();
    fs::create_dir_all(&output)?;
    let mut cases = Vec::new();
    let mut table = String::from(
        "CPU frame work in ms at 1080×760. One warm-up and three fresh runs per case and theme. \
         Noise is the range of repeat p95s. Peak RSS includes fixture setup and screenshots. The diff separates headless background work from window-thread CPU time.\n\n\
         | Case | Theme | Frames | Median | p95 | p99 | Worst | >8.3 | >16.7 | p95 range | Peak MiB |\n\
         |:--|:--|--:|--:|--:|--:|--:|--:|--:|--:|--:|\n",
    );
    for case in Case::ALL
        .into_iter()
        .filter(|case| filter.is_none_or(|name| case.name() == name))
    {
        for theme in ["light", "dark"] {
            log::info!("measuring {} ({theme})", case.name());
            let result = subprocess(case, theme, &output)?;
            let row = table_row(case.name(), theme, &result)?;
            table.push_str(&row);
            cases.push(result);
            fs::write(output.join("frames.md"), &table)?;
            fs::write(
                output.join("frames.json"),
                serde_json::to_vec_pretty(&cases)?,
            )?;
        }
    }
    if cases.is_empty() {
        return Err("unknown measurement case".into());
    }
    io::stdout().write_all(table.as_bytes())?;
    Ok(())
}

fn output_dir() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    PathBuf::from(target).join("avcode-measure")
}

fn subprocess(case: Case, theme: &str, output: &Path) -> Result<Value> {
    let result = Command::new("/usr/bin/time")
        .arg("-l")
        .arg(std::env::current_exe()?)
        .args(["measure", "worker", case.name(), theme])
        .arg(output)
        .output()?;
    let stderr = String::from_utf8_lossy(&result.stderr);
    if !result.status.success() {
        return Err(format!("{} ({theme}) failed: {stderr}", case.name()).into());
    }
    let peak = stderr
        .lines()
        .find_map(|line| line.strip_suffix("maximum resident set size"))
        .ok_or("macOS time did not report peak RSS")?
        .trim()
        .parse::<u64>()?;
    let mut data: Value = serde_json::from_slice(&result.stdout)?;
    data["peak_rss_bytes"] = peak.into();
    Ok(data)
}

fn table_row(case: &str, theme: &str, data: &Value) -> Result<String> {
    let series = data["repeats"].as_array().ok_or("missing repeats")?;
    let mut frames = Vec::new();
    let mut p95s = Vec::new();
    for samples in series {
        let samples = samples.as_array().ok_or("missing frames")?;
        let mut times: Vec<_> = samples
            .iter()
            .filter_map(|frame| frame["cpu_ms"].as_f64())
            .collect();
        if times.is_empty() {
            return Err("measurement produced no frames".into());
        }
        times.sort_by(f64::total_cmp);
        p95s.push(percentile(&times, 95));
        frames.extend(times);
    }
    frames.sort_by(f64::total_cmp);
    p95s.sort_by(f64::total_cmp);
    let over = |ms| frames.iter().filter(|&&time| time > ms).count();
    let peak = data["peak_rss_bytes"].as_f64().ok_or("missing peak RSS")? / 1_048_576.;
    let mut row = String::new();
    writeln!(
        row,
        "| {case} | {theme} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {} | {} | {:.2}–{:.2} | {peak:.1} |",
        frames.len(),
        percentile(&frames, 50),
        percentile(&frames, 95),
        percentile(&frames, 99),
        percentile(&frames, 100),
        over(8.3),
        over(16.7),
        percentile(&p95s, 0),
        percentile(&p95s, 100)
    )?;
    Ok(row)
}

fn percentile(sorted: &[f64], percent: usize) -> f64 {
    sorted[(sorted.len() * percent).div_ceil(100).saturating_sub(1)]
}

pub(super) fn worker(mut args: impl Iterator<Item = String>) -> Result<()> {
    let name = args.next().ok_or("missing case")?;
    let case = Case::ALL
        .into_iter()
        .find(|case| case.name() == name)
        .ok_or("unknown case")?;
    let theme = args.next().ok_or("missing theme")?;
    let mode = match theme.as_str() {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => return Err("choose light or dark".into()),
    };
    let dir = PathBuf::from(args.next().ok_or("missing output path")?);
    let one_shadow = std::env::var_os("AVCODE_MEASURE_ONE_SHADOW").is_some();
    work::use_one_shadow(one_shadow);
    cases::play(case, mode, &mut Samples::default())?;
    let mut repeats = Vec::new();
    let mut raster_ms = Vec::new();
    for repeat in 0..REPEATS {
        let mut samples = Samples::default();
        if repeat == REPEATS - 1 {
            samples.picture = Some(dir.join(format!("{name}-{theme}.png")));
        }
        cases::play(case, mode, &mut samples)?;
        repeats.push(samples.frames);
        raster_ms.extend(samples.raster_ms);
    }
    serde_json::to_writer(
        io::stdout().lock(),
        &json!({
            "case": name, "theme": theme, "repeats": repeats, "capture_ms": raster_ms, "one_shadow": one_shadow,
        }),
    )?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Samples {
    frames: Vec<Value>,
    picture: Option<PathBuf>,
    raster_ms: Vec<f64>,
}

impl Samples {
    pub(super) fn frame(
        &mut self,
        fixture: &mut Fixture,
        phase: &str,
        apply: impl FnOnce(&mut Fixture) -> Result<()>,
    ) -> Result<()> {
        work::start();
        let started = Instant::now();
        apply(fixture)?;
        let applied = started.elapsed();
        fixture.cx.run_until_parked();
        let draw = Instant::now();
        let callbacks = fixture.window(|window, cx| {
            let callbacks = window.simulate_next_frame(cx);
            if phase != "offscreen-stream" || callbacks > 0 {
                window.draw(cx).clear(cx);
            }
            callbacks
        })?;
        let drew = draw.elapsed();
        let total = started.elapsed();
        let quads = fixture.window(|window, _| window.painted_quads().len())?;
        let executor = draw.duration_since(started).saturating_sub(applied);
        self.frames.push(json!({
            "phase": phase, "cpu_ms": total.as_secs_f64() * 1000.,
            "apply_ms": applied.as_secs_f64() * 1000., "draw_ms": drew.as_secs_f64() * 1000.,
            "executor_ms": executor.as_secs_f64() * 1000.,
            "quads": quads, "next_frame_callbacks": callbacks, "work": work::finish(),
        }));
        Ok(())
    }

    /// In test mode, GPUI paints dirty windows when an update finishes.
    /// Diff measurements use those frames and avoid a second explicit draw.
    pub(super) fn diff_input(
        &mut self,
        fixture: &mut Fixture,
        phase: &str,
        apply: impl FnOnce(&mut Fixture) -> Result<()>,
    ) -> Result<()> {
        work::start();
        let started = Instant::now();
        apply(fixture)?;
        self.diff_sample(fixture, phase, started.elapsed(), Duration::ZERO)
    }

    pub(super) fn diff_worker(
        &mut self,
        fixture: &mut Fixture,
        phase: &str,
        stop: impl FnMut(&mut Fixture) -> Result<bool>,
    ) -> Result<()> {
        work::start();
        let started = Instant::now();
        let background = drain_diff(fixture, stop)?;
        self.diff_sample(fixture, phase, started.elapsed(), background)
    }

    fn diff_sample(
        &mut self,
        fixture: &mut Fixture,
        phase: &str,
        total: Duration,
        background: Duration,
    ) -> Result<()> {
        let quads = fixture.window(|window, _| window.painted_quads().len())?;
        self.frames.push(json!({
            "phase": phase,
            "cpu_ms": total.saturating_sub(background).as_secs_f64() * 1000.,
            "background_ms": background.as_secs_f64() * 1000.,
            "quads": quads,
            "work": work::finish(),
        }));
        Ok(())
    }

    pub(super) fn captures_picture(&self) -> bool {
        self.picture.is_some()
    }

    pub(super) fn picture(&mut self, fixture: &mut Fixture) -> Result<()> {
        if let Some(path) = &self.picture {
            fixture.frame()?;
            for _ in 0..8 {
                let started = Instant::now();
                let _ = fixture.cx.capture_screenshot(fixture.window.into())?;
                self.raster_ms.push(started.elapsed().as_secs_f64() * 1000.);
            }
            fixture.capture(path)?;
        }
        Ok(())
    }
}

/// Time background polls separately. Stop before the next paint milestone
/// can be swallowed by the same drain, so text and color get distinct frames.
fn drain_diff(
    fixture: &mut Fixture,
    mut stop: impl FnMut(&mut Fixture) -> Result<bool>,
) -> Result<Duration> {
    let dispatcher = fixture.cx.background_executor.dispatcher().clone();
    let dispatcher = dispatcher
        .as_test()
        .ok_or("diff measurement needs the headless dispatcher")?;
    let mut background = Duration::ZERO;
    while dispatcher.scheduler().pending_task_counts() != (0, 0) {
        let started = Instant::now();
        if dispatcher.tick(true) {
            background += started.elapsed();
        } else if !dispatcher.tick(false) || stop(fixture)? {
            break;
        }
    }
    Ok(background)
}

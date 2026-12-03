//! One delegated thread reads the same everywhere: one name (a blank title
//! is "Untitled agent" in the well, the sidebar and the crumb), one order
//! of a cohort, one time and a done mark in the sidebar. The well lines up
//! with the text column, and a right-to-left title starts beside its mark.

use avcode_events::ThreadId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, ElementId, Pixels, px, size};

use super::{cohort, demo, many, worst};
use crate::snapshots::{Fixture, Result};

pub(super) fn check() -> Result<()> {
    one_name()?;
    one_order()?;
    one_time_and_a_done_mark()?;
    flush_with_the_column()?;
    right_to_left_beside_its_mark()?;
    folders_differ_at_their_end()?;
    Ok(())
}

pub(super) fn named(name: String) -> ElementId {
    ElementId::Name(name.into())
}

/// Every well row in the window: its item, label and place.
pub(super) fn well_rows(fixture: &mut Fixture) -> Result<Vec<(usize, String, Bounds<Pixels>)>> {
    let mut rows = fixture.window(|window, _| {
        (0..400_usize)
            .filter_map(|item| {
                let row = window.try_find(("open-delegation", item))?;
                Some((item, row.label()?.to_owned(), row.bounds()))
            })
            .collect::<Vec<_>>()
    })?;
    rows.sort_by(|a, b| f32::from(a.2.origin.y).total_cmp(&f32::from(b.2.origin.y)));
    Ok(rows)
}

/// Each child's sidebar label, top to bottom.
fn sidebar_children(fixture: &mut Fixture, count: usize) -> Result<Vec<String>> {
    let mut rows = fixture.window(|window, _| {
        (0..count)
            .filter_map(|index| {
                let row = window.try_find(named(format!("sidebar-well-child-{index}")))?;
                Some((row.bounds().origin.y, row.label()?.to_owned()))
            })
            .collect::<Vec<_>>()
    })?;
    rows.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    Ok(rows.into_iter().map(|(_, label)| label).collect())
}

fn one_name() -> Result<()> {
    let mut fixture = cohort(&worst(), size(px(1280.), px(860.)), ThemeMode::Light)?;
    let rows = well_rows(&mut fixture)?;
    let untitled = rows
        .iter()
        .filter(|(_, label, _)| label.starts_with("Untitled agent, "))
        .count();
    if untitled != 1 || rows.iter().any(|(_, label, _)| label.contains('⟨')) {
        let labels: Vec<_> = rows.iter().map(|(_, label, _)| label).collect();
        return Err(format!("the well names a blank title otherwise: {labels:?}").into());
    }
    let sidebar = sidebar_children(&mut fixture, 6)?;
    if !sidebar
        .iter()
        .any(|label| label.starts_with("Untitled agent · "))
        || sidebar
            .iter()
            .any(|label| label.starts_with("<script>alert(1)</script> bold"))
    {
        return Err(format!("the sidebar names a child otherwise: {sidebar:?}").into());
    }
    fixture.click(named("sidebar-well-child-3".into()))?;
    fixture.frame()?;
    let crumb = fixture.window(|window, _| {
        window
            .try_find("title-thread-name")
            .and_then(|name| name.label().map(str::to_owned))
    })?;
    if crumb.as_deref() != Some("Untitled agent") {
        return Err(format!("the crumb names the blank child {crumb:?}").into());
    }
    Ok(())
}

/// The title a label starts with: the well's end at a comma, the
/// sidebar's at a middle dot.
pub(super) fn title_of(label: &str) -> &str {
    label
        .split(" · ")
        .next()
        .and_then(|title| title.split(", ").next())
        .unwrap_or(label)
}

fn one_order() -> Result<()> {
    // Eighteen children made in one instant: ties go by thread id, and the
    // sidebar's sort by activity would put them in yet another order.
    let mut fixture = cohort(&many(18), size(px(1280.), px(1200.)), ThemeMode::Light)?;
    let well: Vec<_> = well_rows(&mut fixture)?
        .into_iter()
        .map(|(_, label, _)| title_of(&label).to_owned())
        .collect();
    let sidebar: Vec<_> = sidebar_children(&mut fixture, 18)?
        .iter()
        .map(|label| title_of(label).to_owned())
        .collect();
    let shown = well.len().min(sidebar.len());
    if shown < 6 || well[..shown] != sidebar[..shown] {
        return Err(format!("the well reads {well:?}, the sidebar {sidebar:?}").into());
    }
    Ok(())
}

fn one_time_and_a_done_mark() -> Result<()> {
    let mut fixture = cohort(&demo(), size(px(1280.), px(860.)), ThemeMode::Dark)?;
    let rows = well_rows(&mut fixture)?;
    for index in 0..demo().len() {
        let child = ThreadId::new(format!("well-child-{index}"));
        let (label, time) = fixture.window(|window, _| {
            let read = |id: String| {
                window
                    .try_find(named(id))
                    .and_then(|element| element.label().map(str::to_owned))
            };
            (
                read(format!("sidebar-{child}")),
                read(format!("sidebar-time-{child}")),
            )
        })?;
        let (Some(label), Some(time)) = (label, time) else {
            return Err(format!("child {index} has no sidebar row or time").into());
        };
        let title = title_of(&label);
        let well = rows
            .iter()
            .find(|(_, row, _)| title_of(row) == title)
            .and_then(|(_, row, _)| row.split(", ").nth(2))
            .and_then(|rest| rest.split(". ").next());
        if well != Some(time.as_str()) {
            return Err(format!("{title}: the sidebar says {time}, the well {well:?}").into());
        }
    }
    // The done child has a mark, told by its shape and word.
    let done = fixture.window(|window, _| {
        window
            .try_find(named("status-well-child-0".into()))
            .is_some()
    })?;
    let label = sidebar_children(&mut fixture, 1)?;
    if !done || !label.first().is_some_and(|label| label.contains(" · Done")) {
        return Err(format!("the done child has no done mark: {label:?}").into());
    }
    Ok(())
}

fn flush_with_the_column() -> Result<()> {
    for width in [px(1280.), px(670.)] {
        let mut fixture = cohort(&demo(), size(width, px(860.)), ThemeMode::Light)?;
        let key = super::first_item(&mut fixture)?;
        let (well, strip) = fixture.window(|window, _| {
            let well = window
                .try_find(("recessed-well", key))
                .map(|well| well.bounds());
            let strip = (0..key + 1)
                .rev()
                .find_map(|index| window.try_find(("disclose-activity", index)))
                .map(|strip| strip.bounds());
            (well, strip)
        })?;
        let (Some(well), Some(strip)) = (well, strip) else {
            return Err("no well or no activity strip".into());
        };
        if (f32::from(well.origin.x) - f32::from(strip.origin.x)).abs() > 0.5 {
            return Err(format!(
                "at {width:?} the well starts at {:?}, the column at {:?}",
                well.origin.x, strip.origin.x
            )
            .into());
        }
    }
    Ok(())
}

fn right_to_left_beside_its_mark() -> Result<()> {
    let mut fixture = cohort(&worst(), size(px(1280.), px(860.)), ThemeMode::Light)?;
    let rows = well_rows(&mut fixture)?;
    let item = rows
        .iter()
        .find(|(_, label, _)| label.starts_with("مراجعة"))
        .map(|(item, _, _)| *item)
        .ok_or("no right-to-left row")?;
    let title = fixture
        .window(|window, _| {
            window
                .try_find(("well-title", item))
                .map(|title| title.bounds())
        })?
        .ok_or("the right-to-left row has no title")?;
    let picture = Picture::of(&mut fixture)?;
    let s = picture.scale;
    let y = (f32::from(title.origin.y) + f32::from(title.size.height) / 2.) * s;
    let left = f32::from(title.origin.x) * s;
    let ground = picture
        .at(left - 3. * s, y)
        .ok_or("the row's ground is off the picture")?;
    let right = f32::from(title.origin.x + title.size.width) * s;
    let first_ink = (0..)
        .map(|step| left + step as f32)
        .take_while(|&x| x < right)
        .find(|&x| {
            picture.at(x, y).is_some_and(|pixel| {
                pixel
                    .iter()
                    .zip(ground)
                    .map(|(a, b)| (a - b).abs())
                    .sum::<i32>()
                    > 90
            })
        })
        .ok_or("the right-to-left title draws nothing")?;
    let gap = (first_ink - left) / s;
    if gap > 24. {
        return Err(format!("the right-to-left title starts {gap} after its mark's gap").into());
    }
    Ok(())
}

/// Two folders whose long names differ only at the end draw two
/// different names: the sidebar cuts a folder name in its middle.
fn folders_differ_at_their_end() -> Result<()> {
    const FOLDER: &str = "/work/northwind-industries-holdings-platform-infrastructure-monorepo";
    let mut fixture = cohort(&demo(), size(px(1080.), px(760.)), ThemeMode::Light)?;
    let folders = [format!("{FOLDER}-0"), format!("{FOLDER}-1")];
    let summaries = folders
        .iter()
        .enumerate()
        .map(|(index, folder)| {
            let mut summary = avcode_events::ThreadSummary::new(
                avcode_events::ThreadInfo {
                    id: ThreadId::new(format!("folder-thread-{index}")),
                    parent: None,
                    driver: avcode_events::DriverSpec::Codex,
                },
                "Check".into(),
                super::CLOCK,
            );
            summary.working_directory = Some(folder.clone());
            avcode_events::EngineEvent::ThreadSummaryChanged { summary }
        })
        .collect();
    fixture.update(|view, window, cx| view.apply_batch(summaries, window, cx))?;
    fixture.frame()?;
    let boxes = fixture.window(|window, _| {
        folders
            .iter()
            .map(|folder| {
                window
                    .try_find(named(format!("folder-name-{folder}")))
                    .map(|name| name.bounds())
            })
            .collect::<Option<Vec<_>>>()
    })?;
    let [first, second] = boxes.as_deref().ok_or("a folder has no name")? else {
        return Err("two folders, two names".into());
    };
    let picture = Picture::of(&mut fixture)?;
    let s = picture.scale;
    let line = |bounds: &Bounds<Pixels>| {
        let y = (f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.) * s;
        let x = f32::from(bounds.origin.x) * s;
        let width = (f32::from(bounds.size.width) * s) as usize;
        (0..width)
            .filter_map(|step| picture.at(x + step as f32, y))
            .collect::<Vec<_>>()
    };
    if line(first) == line(second) {
        return Err("two folders that differ at the end draw the same name".into());
    }
    Ok(())
}

/// The window's picture, to read the pixels a title draws.
pub(super) struct Picture {
    width: u32,
    height: u32,
    pub(super) scale: f32,
    pixels: Vec<u8>,
}

impl Picture {
    pub(super) fn of(fixture: &mut Fixture) -> Result<Self> {
        let window = fixture.window(|window, _| window.viewport_size().width)?;
        let image = fixture.cx.capture_screenshot(fixture.window.into())?;
        let (width, height) = (image.width(), image.height());
        Ok(Self {
            width,
            height,
            scale: width as f32 / f32::from(window),
            pixels: image.into_raw(),
        })
    }

    /// The colour at a point in device pixels.
    pub(super) fn at(&self, x: f32, y: f32) -> Option<[i32; 3]> {
        if x < 0. || y < 0. || x as u32 >= self.width || y as u32 >= self.height {
            return None;
        }
        let start = ((y as u32 * self.width + x as u32) * 4) as usize;
        let pixel = self.pixels.get(start..start + 3)?;
        Some([pixel[0].into(), pixel[1].into(), pixel[2].into()])
    }
}

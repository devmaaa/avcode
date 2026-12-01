use std::time::{Duration, Instant};

use avcode_events::{
    Diff, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolCallUpdate, ToolKind, ToolStatus,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels};

use super::{chunk, end, feed, prompt, wheel};
use crate::snapshots::{Fixture, Result, measure::report::Samples};

pub(super) fn calls(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    let output = "Verified previous line in the replay log\n".repeat(10_000);
    feed(
        fixture,
        [prompt("Check the archive and rerun the replay tools.")],
    )?;
    for group in 0..20 {
        for start in [0, 5] {
            samples.frame(fixture, "call-tools", |fixture| {
                feed(
                    fixture,
                    (start..start + 5).map(|i| {
                        let index = 10 * group + i;
                        let kind = if i == 9 {
                            ToolKind::Execute
                        } else {
                            ToolKind::Read
                        };
                        let mut call = ToolCall::new(
                            id(index),
                            format!("Check replay fixture {index:03}"),
                            kind,
                        );
                        call.status = ToolStatus::InProgress;
                        if i == 9 {
                            call.content.push(ToolCallContent::Terminal {
                                exit_code: None,
                                output: output.clone(),
                            });
                        }
                        ThreadEvent::ToolCall(call)
                    }),
                )
            })?;
        }
        samples.frame(fixture, "settle-tools", |fixture| {
            feed(
                fixture,
                (0..10)
                    .map(|i| {
                        ThreadEvent::ToolCallUpdate(
                            ToolCallUpdate::new(id(10 * group + i)).status(ToolStatus::Completed),
                        )
                    })
                    .chain([chunk("\n\nThe replay fixtures match the log.")]),
            )
        })?;
    }
    samples.picture(fixture)?;
    samples.frame(fixture, "settle-turn", |fixture| feed(fixture, [end()]))
}

fn id(index: usize) -> ToolCallId {
    ToolCallId::new(format!("check-{index:03}"))
}

pub(super) fn diff(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    let mut call = ToolCall::new(id(0), "Update the replay fixture", ToolKind::Edit);
    call.status = ToolStatus::Completed;
    call.content.push(ToolCallContent::Diff(Diff {
        operation: None,
        unified_patch: None,
        path: "src/replay.rs".into(),
        old_text: Some(rust_lines(1)),
        new_text: rust_lines(2),
    }));
    let (id, index) = fixture
        .read(|view| {
            view.active_tab()
                .map(|tab| (tab.info.id.clone(), tab.copy.borrow().items().len() + 1))
        })
        .ok_or("no thread for the diff")?;
    feed(
        fixture,
        [
            prompt("Review the changes to replay.rs."),
            ThreadEvent::ToolCall(call),
            end(),
        ],
    )?;
    fixture.frame()?;
    samples.diff_input(fixture, "open", |fixture| {
        fixture.update(|view, _, cx| view.reveal_conversation_item(&id, index, true, cx))
    })?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !diff_ready(fixture)? {
        if Instant::now() >= deadline {
            return Err("the Rust diff did not become ready".into());
        }
        std::thread::sleep(Duration::from_millis(1));
        samples.diff_worker(fixture, "prepare", diff_ready)?;
    }
    if samples.captures_picture() {
        check_diff_paint(fixture, samples)?;
    } else {
        samples.diff_worker(fixture, "color", |_| Ok(false))?;
    }
    for step in 0..100 {
        let delta = if step < 65 { -90. } else { 90. };
        samples.diff_input(fixture, "scroll", |fixture| {
            wheel(fixture, ("diff-ready", 0usize), delta)
        })?;
    }
    samples.picture(fixture)?;
    samples.diff_input(fixture, "fold", |fixture| {
        fixture.update(|view, _, cx| view.toggle_item(&id, index, cx))
    })
}

fn diff_ready(fixture: &mut Fixture) -> Result<bool> {
    fixture.window(|window, _| window.try_find(("diff-ready", 0usize)).is_some())
}

fn check_diff_paint(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    let raw = rust_rows(fixture)?;
    if raw.is_empty() {
        return Err("the first ready diff paint did not show the Rust source".into());
    }
    let plain = fixture.cx.capture_screenshot(fixture.window.into())?;
    samples.diff_worker(fixture, "color", |_| Ok(false))?;
    if rust_rows(fixture)? != raw {
        return Err("adding diff syntax color moved the visible source lines".into());
    }
    #[cfg(feature = "highlighting")]
    {
        let colored = fixture.cx.capture_screenshot(fixture.window.into())?;
        let width = fixture.window(|window, _| window.viewport_size().width)?;
        let scale = colored.width() as f32 / f32::from(width);
        let changed = raw.iter().any(|(_, bounds)| {
            let left = (f32::from(bounds.left()) * scale) as u32;
            let right = ((f32::from(bounds.right()) * scale) as u32).min(colored.width());
            let top = (f32::from(bounds.top()) * scale) as u32;
            let bottom = ((f32::from(bounds.bottom()) * scale) as u32).min(colored.height());
            (top..bottom)
                .any(|y| (left..right).any(|x| plain.get_pixel(x, y) != colored.get_pixel(x, y)))
        });
        if !changed {
            return Err("the ready diff did not gain syntax color".into());
        }
    }
    #[cfg(not(feature = "highlighting"))]
    let _ = plain;
    Ok(())
}

fn rust_rows(fixture: &mut Fixture) -> Result<Vec<(String, Bounds<Pixels>)>> {
    fixture.window(|window, _| {
        window
            .find_all("source")
            .iter()
            .filter_map(|source| {
                let label = source
                    .label()
                    .filter(|label| label.starts_with("let record_"))?;
                source
                    .visible()
                    .then(|| (label.to_owned(), source.bounds()))
            })
            .collect()
    })
}

fn rust_lines(version: usize) -> String {
    (0..5_000)
        .map(|i| {
            let value = if (100..600).contains(&i) {
                i + version
            } else {
                i
            };
            format!("let record_{i} = Entry::new({value});\n")
        })
        .collect()
}

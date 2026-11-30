use avcode_events::{DriverSpec, EngineEvent, ThreadActivity, ThreadId};
use gpui_kit::test::TestWindowExt as _;

use super::{CLOCK, key, wheel};
use crate::snapshots::{Fixture, Result, measure::report::Samples, shell::make_summary};

pub(super) fn sidebar(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    fixture.update(|view, window, cx| {
        let events = (0..2_000)
            .map(|i| EngineEvent::ThreadSummaryChanged {
                summary: make_summary(i, CLOCK),
            })
            .collect();
        view.apply_batch(events, window, cx);
    })?;
    fixture.frame()?;
    // Five receipts every six frames is 50 summary changes per second at 60 Hz.
    for step in 0..120 {
        samples.frame(
            fixture,
            if step < 60 { "sidebar" } else { "switcher" },
            |fixture| {
                if step % 6 == 0 {
                    update_summaries(fixture, step)?;
                }
                if step < 60 {
                    wheel(fixture, "thread-sidebar", -65.)?;
                } else if step == 60 {
                    key(fixture, "cmd-k", false)?;
                } else if let Some(character) = "replay case 1500".get((step - 61)..(step - 60)) {
                    key(
                        fixture,
                        if character == " " { "space" } else { character },
                        true,
                    )?;
                }
                Ok(())
            },
        )?;
    }
    if !fixture.window(|window, _| window.try_find("thread-switcher").is_some())? {
        return Err("the thread switcher did not open".into());
    }
    samples.picture(fixture)
}

fn update_summaries(fixture: &mut Fixture, step: usize) -> Result<()> {
    fixture.update(|view, window, cx| {
        let events = (0..5)
            .map(|offset| {
                let index = 12 + (step * 37 + offset * 59) % 1_988;
                let mut summary = make_summary(index as u64, CLOCK);
                summary.activity = ThreadActivity::Running;
                summary.activity_order = (2_000 + step + offset) as u64;
                EngineEvent::ThreadSummaryChanged { summary }
            })
            .collect();
        view.apply_batch(events, window, cx);
    })
}

pub(super) fn drafts(fixture: &mut Fixture, samples: &mut Samples) -> Result<()> {
    let mut ids = Vec::new();
    for index in 0..20 {
        let mut summary = make_summary(index + 12, CLOCK);
        summary.info.id = ThreadId::new(format!("draft-{index:02}"));
        summary.info.driver = DriverSpec::Scripted {
            script: "markdown-tour".into(),
        };
        let info = summary.info.clone();
        ids.push(info.id.clone());
        fixture.update(|view, window, cx| {
            view.apply_batch(
                vec![EngineEvent::ThreadSummaryChanged { summary }],
                window,
                cx,
            );
            view.open_snapshot_tabs(std::iter::once(info.clone()));
            view.select_thread(&info.id, window, cx);
        })?;
        let editor = fixture.read(|view| view.snapshot_composer());
        fixture.window(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_value(
                    format!(
                        "Draft {index:02}\n{}",
                        "Check the saved entry against the original record.\n".repeat(180)
                    ),
                    window,
                    cx,
                );
            });
        })?;
        fixture.frame()?;
    }
    for index in (0..20).cycle().take(120) {
        samples.frame(fixture, "switch", |fixture| {
            fixture.update(|view, window, cx| view.select_thread(&ids[index], window, cx))
        })?;
        let editor = fixture.read(|view| view.snapshot_composer());
        let correct = fixture.window(|_, cx| {
            editor
                .read(cx)
                .value()
                .starts_with(&format!("Draft {index:02}"))
        })?;
        if !correct {
            return Err("a thread switch lost its draft".into());
        }
    }
    samples.picture(fixture)
}

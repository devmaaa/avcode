//! The sidebar's edge cases in the design's look: a folder whose only
//! thread is open above a folded folder (with the keyboard cursor on the
//! folder's header, right above the latch), the open thread as the last row
//! of a folder before the next one, and one flat list.

use avcode_events::{DriverSpec, EngineEvent, ThreadActivity, ThreadId, ThreadInfo, ThreadSummary};

use super::content::{AVCODE, KTAV, MINUTE, NOW};
use crate::preferences;
use crate::snapshots::{Fixture, Result};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Case {
    /// "avcode" holds only the open thread; "No working folder" is folded.
    LoneOpen,
    /// The open thread closes its folder; another folder follows, then a
    /// folded one.
    LastOpen,
    /// One flat list, no folders.
    Flat,
}

fn thread(id: &str, title: &str, folder: Option<&str>, minutes: u64) -> ThreadSummary {
    let time = NOW - minutes * MINUTE;
    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new(id),
            parent: None,
            driver: DriverSpec::Claude,
        },
        title.into(),
        time,
    );
    summary.working_directory = folder.map(Into::into);
    summary.activity_order = time;
    summary
}

/// Seven threads without a working folder, as a person's first threads are.
fn loose() -> Vec<ThreadSummary> {
    [
        "javascript",
        "hi",
        "notes",
        "draft",
        "ideas",
        "todo",
        "scratch",
    ]
    .iter()
    .enumerate()
    .map(|(index, title)| {
        thread(
            &format!("loose-{index}"),
            title,
            None,
            (index as u64 + 11) * 60,
        )
    })
    .collect()
}

pub(crate) fn apply(case: Case, fixture: &mut Fixture) -> Result<()> {
    let open = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("the open thread")?;
    let mut mine = thread("", "Snapshot baseline diff", Some(AVCODE), 30);
    mine.info.id = open;
    mine.model = Some("Claude Sonnet 4.6".into());
    let mut summaries = vec![mine];
    match case {
        Case::LoneOpen => summaries.extend(loose()),
        Case::LastOpen | Case::Flat => {
            summaries.push(thread("dock", "Modular constructor dock", Some(AVCODE), 2));
            summaries.push(thread(
                "receipts",
                "Delegation wake receipts",
                Some(AVCODE),
                9,
            ));
            let mut waiting = thread("etched", "Etched separator dark calibration", Some(KTAV), 6);
            waiting.activity = ThreadActivity::Running;
            summaries.push(waiting);
            summaries.push(thread("radius", "Concentric radius audit", Some(KTAV), 120));
            summaries.extend(loose().into_iter().take(3));
        }
    }
    fixture.update(|view, window, cx| {
        view.apply_batch(
            summaries
                .into_iter()
                .map(|summary| EngineEvent::ThreadSummaryChanged { summary })
                .collect(),
            window,
            cx,
        );
        if case != Case::Flat {
            view.set_snapshot_pref(preferences::Change::ToggleFolder(None), window, cx);
        } else {
            view.set_snapshot_pref(
                preferences::Change::Grouping(preferences::Grouping::Flat),
                window,
                cx,
            );
        }
    })?;
    fixture.frame().map(|_| ())
}

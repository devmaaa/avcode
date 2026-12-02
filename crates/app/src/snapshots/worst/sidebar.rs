//! The sidebar's worst-case threads, fed as the engine's thread summaries:
//! folders with long and non-Latin names, titles at the engine's limits, a
//! parent whose six delegated threads carry the worst titles, every
//! activity at once, and, for the maximum, 1,284 threads.

use avcode_events::{
    DriverSpec, EngineEvent, Harness, ThreadActivity, ThreadId, ThreadInfo, ThreadSummary,
};

use super::Data;
use crate::snapshots::{Fixture, Result};

const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;

/// A folder whose last part is longer than the sidebar is wide.
pub(super) const LONG_FOLDER: &str = "/Users/aleksandra.wisniewska-kowalczyk/dev/northwind-industries-holdings-platform-infrastructure-monorepo";
const CJK_FOLDER: &str = "/Users/wang/项目/王秀英的设计系统";
const SHORT_FOLDER: &str = "/a";

/// Thread titles a person really ends up with: the derived title at its
/// 80-character limit, a manual title (unbounded) with a newline in it,
/// right-to-left, CJK, emoji first, markup, one letter.
const TITLES: [&str; 9] = [
    "Aleksandra Wiśniewska-Kowalczyk asked why the dark seams look brighter on 1x…",
    "Renamed: Q3 Board Deck — FINAL (revised) v12 [approved by legal] — calibrate every etched seam, the recessed well, the decision deck and the composer for Retina and non-Retina displays\nsecond line",
    "مراجعة ترتيب إعادة التشغيل بعد انقطاع الاتصال بالخادم",
    "王秀英的设计系统审查",
    "🦊 Fox and 👩🏽‍💻 Priya pair on the shelf",
    "<script>alert(1)</script> &amp; **bold**",
    "J",
    "Benachrichtigungseinstellungen",
    "Đặng Thị Ngọc Hân",
];

/// Child titles at the delegation limit of 120 bytes.
const CHILDREN: [&str; 6] = [
    "Refactor anodized dark theme tokens — Đặng Thị Ngọc Hân & Aleksandra Wiśniewska-Kowalczyk (QA)",
    "Donaudampfschifffahrtsgesellschaftskapitänswitwenrentenversicherungsbeitragsrückerstattung",
    "مراجعة ترتيب إعادة التشغيل بعد انقطاع الاتصال بالخادم",
    "   ",
    "<script>alert(1)</script> **bold** &amp; 👩🏽‍💻 Priya",
    "J",
];

const ACTIVITIES: [ThreadActivity; 8] = [
    ThreadActivity::WaitingForPermission,
    ThreadActivity::Running,
    ThreadActivity::Failed,
    ThreadActivity::Idle,
    ThreadActivity::WaitingForQuestion,
    ThreadActivity::Stalled,
    ThreadActivity::Interrupted,
    ThreadActivity::WaitingForChildren,
];

fn thread(id: String, title: &str, folder: Option<&str>, at: u64) -> ThreadSummary {
    let mut summary = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new(id),
            parent: None,
            driver: DriverSpec::Claude,
        },
        title.into(),
        at,
    );
    summary.working_directory = folder.map(Into::into);
    summary.activity_order = at;
    summary.updated_at_ms = at;
    summary
}

fn worst(now: u64) -> Vec<ThreadSummary> {
    let folders = [
        Some(LONG_FOLDER),
        Some(CJK_FOLDER),
        Some(SHORT_FOLDER),
        None,
    ];
    let ages = [0, 1, 59, 61, 60 * 23, DAY / MINUTE * 12, DAY / MINUTE * 400];
    let mut summaries: Vec<_> = TITLES
        .iter()
        .enumerate()
        .map(|(index, title)| {
            let at = now.saturating_sub(ages[index % ages.len()] * MINUTE);
            let mut summary = thread(
                format!("worst-{index}"),
                title,
                folders[index % folders.len()],
                at,
            );
            summary.activity = ACTIVITIES[index % ACTIVITIES.len()];
            summary.unread = index % 3 == 0;
            summary.title_is_manual = index == 1;
            summary.info.driver = [
                DriverSpec::Claude,
                DriverSpec::Codex,
                DriverSpec::Antigravity,
            ][index % 3]
                .clone();
            summary
        })
        .collect();
    // A parent in the long folder whose six delegated threads carry the
    // worst titles and every state, the elapsed time up to 102 minutes.
    let parent = ThreadId::new("worst-parent");
    let mut head = thread(
        parent.0.clone(),
        TITLES[0],
        Some(LONG_FOLDER),
        now.saturating_sub(2 * MINUTE),
    );
    head.activity = ThreadActivity::WaitingForChildren;
    summaries.push(head);
    for (index, title) in CHILDREN.iter().enumerate() {
        let started = now.saturating_sub([6_120, 95, 3, 12, 40, 8][index] * 1_000);
        let mut child = thread(
            format!("worst-child-{index}"),
            title,
            Some(LONG_FOLDER),
            started,
        );
        child.info.parent = Some(parent.clone());
        child.info.driver = DriverSpec::Scripted {
            script: "worst-case".into(),
        };
        child.delegated_harness =
            Some([Harness::Codex, Harness::ClaudeCode, Harness::Antigravity][index % 3]);
        child.turn_started_at_ms = Some(started);
        child.activity = ACTIVITIES[index % 4];
        summaries.push(child);
    }
    summaries
}

fn one(now: u64) -> Vec<ThreadSummary> {
    vec![thread("one-0".into(), "J", Some(SHORT_FOLDER), now)]
}

/// The realistic maximum: a person who has used avcode daily for a year
/// has 1,284 threads in 40 folders.
fn maximum(now: u64) -> Vec<ThreadSummary> {
    let mut summaries = worst(now);
    summaries.extend((0..1_284u64).map(|index| {
        let folder = format!("{LONG_FOLDER}-{}", index % 40);
        let mut summary = thread(
            format!("max-{index}"),
            TITLES[(index % TITLES.len() as u64) as usize],
            Some(&folder),
            now.saturating_sub(index * 7 * MINUTE),
        );
        summary.activity = ACTIVITIES[(index % ACTIVITIES.len() as u64) as usize];
        summary.unread = index % 5 == 0;
        summary
    }));
    summaries
}

/// Every folder `data` puts in the sidebar.
pub(super) fn folders(data: Data) -> Vec<String> {
    let mut folders: Vec<String> = [LONG_FOLDER, CJK_FOLDER, SHORT_FOLDER]
        .into_iter()
        .map(str::to_owned)
        .collect();
    if data == Data::Maximum {
        folders.extend((0..40).map(|index| format!("{LONG_FOLDER}-{index}")));
    }
    folders
}

/// Feed `data`'s threads to the sidebar, the open thread among them.
pub(super) fn apply(data: Data, fixture: &mut Fixture, now: u64) -> Result<()> {
    let summaries = match data {
        Data::Worst | Data::Failed => worst(now),
        Data::One => one(now),
        Data::Maximum => maximum(now),
        Data::Empty => Vec::new(),
    };
    if summaries.is_empty() {
        return Ok(());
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
    })?;
    fixture.frame().map(|_| ())
}

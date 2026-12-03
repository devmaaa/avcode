use avcode_events::{DriverSpec, ThreadActivity, ThreadInfo};

use super::*;
use crate::preferences::{Grouping, Preferences};
use crate::thread_index::Summaries;

fn summary(id: &str, parent: Option<&str>, folder: &str, order: u64) -> ThreadSummary {
    let mut thread = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new(id),
            parent: parent.map(ThreadId::new),
            driver: DriverSpec::Codex,
        },
        id.into(),
        1,
    );
    thread.working_directory = Some(folder.into());
    thread.activity_order = order;
    thread
}

fn tree() -> Summaries {
    [
        summary("top", None, "/work", 30),
        summary("child", Some("top"), "/work", 31),
        summary("middle", None, "/work", 20),
        summary("other", None, "/else", 10),
    ]
    .into_iter()
    .map(|thread| (thread.info.id.clone(), Rc::new(thread)))
    .collect()
}

/// What a person sees: the rows in order, each with its summary, and
/// each folder's totals.
fn seen(rows: &Projection) -> Vec<String> {
    rows.visible
        .iter()
        .map(|row| match row {
            Row::Folder(folder) => format!("{} {:?}", folder.name, folder.totals),
            Row::Thread(index) => {
                let row = &rows.threads[*index];
                format!(
                    "{} {:?} {} {}",
                    row.summary.info.id.0,
                    Status::of(&row.summary),
                    row.summary.activity_order,
                    row.labels().title
                )
            }
        })
        .collect()
}

/// Applies `next` both ways: patched into the projection of `threads`, and
/// rebuilt; whether it patched, and that both show the same.
fn apply(threads: &mut Summaries, prefs: &Preferences, next: ThreadSummary) -> bool {
    let mut rows = Projection::build(threads, prefs, false);
    // Labels made before the change must not survive it.
    for row in &rows.threads {
        let _ = row.labels();
    }
    let next = Rc::new(next);
    let previous = threads.insert(next.info.id.clone(), Rc::clone(&next));
    let _ = crate::thread_index::work::take();
    let patched = previous.is_some_and(|previous| rows.patch(&previous, &next));
    // A patch counts as one and builds nothing.
    assert_eq!(
        crate::thread_index::work::take(),
        crate::thread_index::work::Counts {
            rebuilds: 0,
            patches: usize::from(patched && next.archived == rows_archived(&rows)),
        }
    );
    if patched {
        assert_eq!(
            seen(&rows),
            seen(&Projection::build(threads, prefs, false)),
            "a patch shows what a rebuild shows"
        );
    }
    patched
}

fn rows_archived(rows: &Projection) -> bool {
    rows.places.archived
}

fn prefs(grouping: Grouping) -> Preferences {
    Preferences {
        grouping,
        ..Preferences::default()
    }
}

#[test]
fn streaming_into_the_newest_thread_patches_its_row() {
    for grouping in [Grouping::Folder, Grouping::Flat] {
        let mut threads = tree();
        let mut next = summary("top", None, "/work", 40);
        next.activity = ThreadActivity::Running;
        assert!(apply(&mut threads, &prefs(grouping), next), "{grouping:?}");
        // A child becoming ready changes its folder's totals only.
        let mut ready = summary("child", Some("top"), "/work", 31);
        ready.unread = true;
        assert!(apply(&mut threads, &prefs(grouping), ready), "{grouping:?}");
        let mut waiting = summary("middle", None, "/work", 20);
        waiting.activity = ThreadActivity::WaitingForPermission;
        assert!(
            apply(&mut threads, &prefs(grouping), waiting),
            "{grouping:?}"
        );
    }
}

#[test]
fn a_change_that_moves_or_renames_a_row_rebuilds() {
    let prefs = prefs(Grouping::Folder);
    let cases = [
        // Passes the thread above it.
        summary("middle", None, "/work", 35),
        // Another folder.
        summary("middle", None, "/new", 20),
        // A new title (deep children name their parent).
        {
            let mut renamed = summary("middle", None, "/work", 20);
            renamed.title = "Renamed".into();
            renamed
        },
        // Pinned moves it to the top.
        {
            let mut pinned = summary("other", None, "/else", 10);
            pinned.pinned = true;
            pinned
        },
        // Archived leaves the page.
        {
            let mut archived = summary("other", None, "/else", 10);
            archived.archived = true;
            archived
        },
        // A thread the list does not have yet.
        summary("new", None, "/work", 1),
    ];
    for next in cases {
        let id = next.info.id.0.clone();
        assert!(!apply(&mut tree(), &prefs, next), "{id}");
    }
}

#[test]
fn a_hidden_child_that_starts_waiting_rebuilds_for_its_parents_mark() {
    let mut prefs = prefs(Grouping::Folder);
    prefs.collapsed_parents.insert(ThreadId::new("top"));
    let mut waiting = summary("child", Some("top"), "/work", 31);
    waiting.activity = ThreadActivity::WaitingForPermission;
    assert!(!apply(&mut tree(), &prefs, waiting));
    // Without a new waiting state it patches.
    let mut read = summary("child", Some("top"), "/work", 31);
    read.unread = true;
    assert!(apply(&mut tree(), &prefs, read));
}

#[test]
fn the_waiting_count_moves_by_the_rows_change() {
    let previous = summary("a", None, "/work", 1);
    let mut next = previous.clone();
    next.activity = ThreadActivity::WaitingForPermission;
    assert_eq!(waiting_change(&previous, &next), 1);
    assert_eq!(waiting_change(&next, &previous), -1);
    assert_eq!(waiting_change(&previous, &previous), 0);
}

#[test]
fn a_thread_in_a_parent_cycle_rebuilds() {
    let mut threads: Summaries = [
        summary("a", Some("b"), "/work", 2),
        summary("b", Some("a"), "/work", 1),
    ]
    .into_iter()
    .map(|thread| (thread.info.id.clone(), Rc::new(thread)))
    .collect();
    // Where the cycle comes in depends on the sort.
    assert!(!apply(
        &mut threads,
        &prefs(Grouping::Flat),
        summary("b", Some("a"), "/work", 3)
    ));
}

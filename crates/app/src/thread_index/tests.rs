use avcode_events::{DriverSpec, ThreadInfo};

use super::*;

fn summary(id: &str, parent: Option<&str>, folder: &str) -> ThreadSummary {
    let mut thread = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new(id),
            parent: parent.map(ThreadId::new),
            driver: DriverSpec::Codex,
        },
        id.into(),
        0,
    );
    thread.working_directory = Some(folder.into());
    thread
}

fn summaries(threads: impl IntoIterator<Item = ThreadSummary>) -> Summaries {
    threads
        .into_iter()
        .map(|thread| (thread.info.id.clone(), Rc::new(thread)))
        .collect()
}

#[test]
fn folder_keys_disambiguate_equal_names_and_descendants_keep_their_lineage() {
    let threads = summaries([
        summary("a", None, "/home/notes"),
        summary("b", Some("a"), "/delegated/child"),
        summary("c", Some("b"), "/delegated/grandchild"),
        summary("d", None, "/work/notes"),
    ]);
    let mut prefs = Preferences::default();
    prefs.collapsed.insert(Some("/home/notes".into()));
    let rows = Projection::build(&threads, &prefs, false);
    assert_eq!(rows.visible.len(), 3);
    // A folder counts its own top-level threads: the child and grandchild
    // sit under their parent's line.
    assert!(
        matches!(&rows.visible[0], Row::Folder(folder) if folder.name.as_ref() == "notes"
        && folder.context.as_deref() == Some("/home") && folder.totals.threads == 1)
    );
    assert!(
        matches!(&rows.visible[1], Row::Folder(folder) if folder.context.as_deref() == Some("/work"))
    );
    assert_eq!(rows.threads[2].depth, 2);
    assert!(
        rows.threads[2]
            .labels()
            .description
            .as_ref()
            .contains("grandchild")
    );
    assert_eq!(rows.positions[&ThreadId::new("d")], 2);
}

#[test]
fn sorting_keeps_pins_first_and_orders_siblings_by_the_chosen_time() {
    let mut older = summary("older", None, "/work");
    older.created_at_ms = 1;
    older.updated_at_ms = 100;
    let mut newer = summary("newer", None, "/work");
    newer.created_at_ms = 2;
    let mut pinned = summary("pinned", None, "/work");
    pinned.pinned = true;
    let threads = summaries([older, newer, pinned]);
    let prefs = Preferences {
        grouping: Grouping::Flat,
        ..Preferences::default()
    };
    let order = |prefs: &Preferences| {
        Projection::build(&threads, prefs, false)
            .threads
            .into_iter()
            .map(|r| r.labels().title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&prefs), ["pinned", "older", "newer"]);
    assert_eq!(
        order(&Preferences {
            sort: Sort::Created,
            ..prefs
        }),
        ["pinned", "newer", "older"]
    );
}

#[test]
fn a_child_with_newer_activity_stays_below_its_parent_in_creation_order() {
    let mut parent = summary("parent", None, "/work");
    parent.activity_order = 1;
    // The child made first has the oldest activity, and the child with the
    // newest activity was made between the other two: activity would put
    // them in another order.
    let mut first = summary("z-first", Some("parent"), "/work");
    first.created_at_ms = 10;
    first.activity_order = 2;
    let mut second = summary("y-second", Some("parent"), "/work");
    second.created_at_ms = 20;
    second.activity_order = 4;
    let mut third = summary("a-third", Some("parent"), "/work");
    third.created_at_ms = 30;
    third.activity_order = 3;
    let mut tie = summary("b-tie", Some("parent"), "/work");
    tie.created_at_ms = 30;
    tie.activity_order = 5;
    for sort in [Sort::Activity, Sort::Created] {
        let rows = Projection::build(
            &summaries([
                parent.clone(),
                first.clone(),
                second.clone(),
                third.clone(),
                tie.clone(),
            ]),
            &Preferences {
                sort,
                ..Preferences::default()
            },
            false,
        );
        let order: Vec<_> = rows
            .threads
            .iter()
            .map(|row| row.labels().title.as_ref())
            .collect();
        assert_eq!(
            order,
            ["parent", "z-first", "y-second", "a-third", "b-tie"],
            "{sort:?}"
        );
    }
}

#[test]
fn malformed_parent_cycles_still_show_each_thread_once() {
    let threads = summaries([
        summary("a", Some("b"), "/work"),
        summary("b", Some("a"), "/work"),
        summary("c", Some("missing"), "/else"),
    ]);
    let rows = Projection::build(&threads, &Preferences::default(), false);
    assert_eq!(rows.threads.len(), 3);
    assert_eq!(rows.threads[0].labels().title, "c");
    assert_eq!(rows.threads[2].depth, 1);
}

#[test]
fn titles_clean_derived_markup_and_keep_persons_own_spelling() {
    let mut thread = summary("one", None, "/work");
    thread.title = "Check log entry **001** in `a_file`".into();
    assert_eq!(title(&thread), "Check log entry 001 in a_file");
    thread.title_is_manual = true;
    assert_eq!(title(&thread), thread.title);
}

#[test]
fn cursor_starts_from_the_edge_and_stops_at_both_ends() {
    assert_eq!(move_cursor(None, 0, 1), None);
    assert_eq!(move_cursor(None, 20, 1), Some(0));
    assert_eq!(move_cursor(None, 20, -1), Some(19));
    assert_eq!(move_cursor(Some(19), 20, 8), Some(19));
    assert_eq!(move_cursor(Some(0), 20, -8), Some(0));
}

#[test]
fn deep_and_wide_branches_have_direct_positions_and_keep_the_immediate_parent() {
    let root = summary("root", None, "/work");
    let deep = (0..1000).map(|index| {
        let parent = if index == 0 {
            "root".to_owned()
        } else {
            format!("deep-{}", index - 1)
        };
        summary(&format!("deep-{index}"), Some(&parent), "/work")
    });
    let wide = (0..999).map(|index| summary(&format!("wide-{index}"), Some("root"), "/work"));
    let threads = summaries(std::iter::once(root).chain(deep).chain(wide));
    let rows = Projection::build(&threads, &Preferences::default(), false);
    assert_eq!(rows.threads.len(), 2000);
    assert_eq!(rows.positions.len(), 2000);
    let Row::Thread(index) = rows.visible[rows.positions[&ThreadId::new("deep-999")]] else {
        unreachable!()
    };
    let deepest = &rows.threads[index];
    assert_eq!(deepest.depth, 1000);
    assert_eq!(deepest.indent(), 4);
    assert_eq!(
        deepest.labels().parent_label.as_deref(),
        Some("Parent: deep-998")
    );
    assert_eq!(rows.folder_positions[&Some("/work".into())], 0);
}

#[test]
fn durable_activity_orders_after_a_wall_clock_correction() {
    let mut older = summary("older", None, "/work");
    older.updated_at_ms = 86_460_000;
    older.activity_order = 1;
    let mut newer = summary("newer", None, "/work");
    newer.updated_at_ms = 60_000;
    newer.activity_order = 2;
    let threads = summaries([older, newer]);
    let rows = Projection::build(&threads, &Preferences::default(), false);
    assert_eq!(rows.threads[0].labels().title, "newer");
    assert_eq!(recency(86_460_000, 60_000), "now");
}

#[test]
fn a_collapsed_parent_rolls_up_hidden_attention_in_both_groupings() {
    let parent = ThreadId::new("parent");
    let child = ThreadId::new("child");
    let grandchild = ThreadId::new("grandchild");
    let mut waiting = summary("grandchild", Some("child"), "/work");
    waiting.activity = avcode_events::ThreadActivity::WaitingForPermission;
    let threads = summaries([
        summary("parent", None, "/work"),
        summary("child", Some("parent"), "/work"),
        waiting,
        summary("other", None, "/work"),
    ]);
    for grouping in [Grouping::Folder, Grouping::Flat] {
        let mut prefs = Preferences {
            grouping,
            ..Preferences::default()
        };
        prefs.apply(crate::preferences::Change::ToggleChildren(parent.clone()));
        prefs.apply(crate::preferences::Change::ToggleChildren(child.clone()));
        let rows = Projection::build(&threads, &prefs, false);
        assert_eq!(rows.hidden_by[&child], parent);
        assert_eq!(rows.hidden_by[&grandchild], parent);
        assert!(!rows.positions.contains_key(&child));
        assert!(rows.positions.contains_key(&ThreadId::new("other")));
        assert!(
            rows.threads
                .iter()
                .any(|row| row.summary.info.id == parent && row.child_needs_attention)
        );

        prefs.apply(crate::preferences::Change::ToggleChildren(parent.clone()));
        let rows = Projection::build(&threads, &prefs, false);
        assert_eq!(rows.hidden_by[&grandchild], child);
        assert!(rows.positions.contains_key(&child));
        assert!(
            rows.threads
                .iter()
                .any(|row| row.summary.info.id == child && row.child_needs_attention)
        );
    }
}

#[test]
fn changing_a_summary_does_not_format_labels_for_offscreen_threads() {
    let mut threads =
        summaries((0..2_000).map(|index| summary(&format!("replay-{index:04}"), None, "/work")));
    let id = ThreadId::new("replay-1000");
    let first = Projection::build(&threads, &Preferences::default(), false);
    let Some(thread) = threads.get(&id) else {
        panic!("no thread {id}");
    };
    let mut changed = thread.as_ref().clone();
    changed.model = Some("new-model".into());
    threads.insert(id.clone(), Rc::new(changed));
    let second = Projection::build(&threads, &Preferences::default(), false);
    assert!(first.threads.iter().all(|row| row.labels.get().is_none()));
    assert!(second.threads.iter().all(|row| row.labels.get().is_none()));
    let Row::Thread(row) = second.visible[second.positions[&id]] else {
        panic!("changed thread did not have a row");
    };
    assert!(
        second.threads[row]
            .labels()
            .description
            .contains("new-model")
    );
    assert_eq!(
        second
            .threads
            .iter()
            .filter(|row| row.labels.get().is_some())
            .count(),
        1
    );
}

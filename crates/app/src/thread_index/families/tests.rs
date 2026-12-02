use avcode_events::{
    DriverSpec, Harness, PendingPermissionSummary, PermissionId, Seq, ThreadActivity, ThreadInfo,
    ThreadSummary, ToolCallId,
};

use super::*;

fn child(id: &str, parent: &str, created: u64) -> ThreadSummary {
    let mut thread = ThreadSummary::new(
        ThreadInfo {
            id: ThreadId::new(id),
            parent: Some(ThreadId::new(parent)),
            driver: DriverSpec::Codex,
        },
        id.into(),
        created,
    );
    thread.delegated_harness = Some(Harness::Codex);
    thread
}

fn ids(families: &Families, parent: &str) -> Vec<String> {
    families
        .of(&ThreadId::new(parent))
        .map(|family| family.children().map(|id| id.0.clone()).collect())
        .unwrap_or_default()
}

fn waiting(mut thread: ThreadSummary) -> ThreadSummary {
    thread.activity = ThreadActivity::WaitingForPermission;
    thread
}

#[test]
fn children_are_oldest_first_and_ties_go_by_id() {
    let mut families = Families::default();
    for thread in [
        child("c", "p", 30),
        child("b", "p", 10),
        child("a", "p", 30),
        child("x", "q", 5),
    ] {
        families.observe(&thread);
    }
    assert_eq!(ids(&families, "p"), ["b", "a", "c"]);
    assert_eq!(ids(&families, "q"), ["x"]);
    assert_eq!(families.of(&ThreadId::new("p")).map(Family::len), Some(3));
    assert_eq!(
        families.parent_of(&ThreadId::new("a")),
        Some(&ThreadId::new("p"))
    );
}

#[test]
fn only_delegated_unarchived_children_belong() {
    let mut families = Families::default();
    let mut made = child("made", "p", 1);
    made.delegated_harness = None;
    let mut archived = child("old", "p", 2);
    archived.archived = true;
    let mut root = child("root", "p", 3);
    root.info.parent = None;
    for thread in [made, archived, root] {
        families.observe(&thread);
    }
    assert!(families.of(&ThreadId::new("p")).is_none());
}

#[test]
fn a_summary_change_keeps_place_and_counts_who_waits() {
    let mut families = Families::default();
    families.observe(&child("a", "p", 1));
    families.observe(&child("b", "p", 2));
    let family = |families: &Families| families.of(&ThreadId::new("p")).map(Family::waiting);
    assert_eq!(family(&families), Some(0));
    families.observe(&waiting(child("b", "p", 2)));
    assert_eq!(family(&families), Some(1));
    // The same change twice counts once.
    families.observe(&waiting(child("b", "p", 2)));
    assert_eq!(family(&families), Some(1));
    let mut asked = child("a", "p", 1);
    asked.pending_permissions.push(PendingPermissionSummary {
        id: PermissionId("r".into()),
        tool_call: ToolCallId("t".into()),
        title: "Run".into(),
        seq: Seq(1),
        subagent: None,
        options: Vec::new(),
    });
    families.observe(&asked);
    assert_eq!(family(&families), Some(2));
    families.observe(&child("b", "p", 2));
    assert_eq!(family(&families), Some(1));
    assert_eq!(ids(&families, "p"), ["a", "b"]);
}

#[test]
fn archiving_moving_and_deleting_leave_the_family() {
    let mut families = Families::default();
    families.observe(&waiting(child("a", "p", 1)));
    families.observe(&child("b", "p", 2));
    let mut archived = waiting(child("a", "p", 1));
    archived.archived = true;
    families.observe(&archived);
    assert_eq!(ids(&families, "p"), ["b"]);
    assert_eq!(
        families.of(&ThreadId::new("p")).map(Family::waiting),
        Some(0)
    );
    // A changed creation time moves the child to its new place.
    families.observe(&child("a", "p", 3));
    assert_eq!(ids(&families, "p"), ["b", "a"]);
    families.observe(&child("a", "q", 3));
    assert_eq!(ids(&families, "p"), ["b"]);
    assert_eq!(ids(&families, "q"), ["a"]);
    families.forget(&ThreadId::new("b"));
    assert!(families.of(&ThreadId::new("p")).is_none());
    assert_eq!(families.parent_of(&ThreadId::new("b")), None);
    families.clear();
    assert!(families.of(&ThreadId::new("q")).is_none());
}

#[test]
fn updates_touch_the_family_not_every_thread() {
    let mut families = Families::default();
    for index in 0..1_000u64 {
        families.observe(&child(
            &format!("other-{index}"),
            &format!("q{index}"),
            index,
        ));
    }
    families.observe(&child("a", "p", 1));
    let before = families.touched();
    for _ in 0..10 {
        families.observe(&waiting(child("a", "p", 1)));
        families.observe(&child("a", "p", 1));
    }
    assert!(families.touched() - before <= 20, "{}", families.touched());
}

#[test]
fn order_agrees_with_the_index() {
    let left = child("a", "p", 5);
    let right = child("b", "p", 5);
    assert_eq!(order(&left, &right), Ordering::Less);
    assert_eq!(order(&child("z", "p", 1), &left), Ordering::Less);
}

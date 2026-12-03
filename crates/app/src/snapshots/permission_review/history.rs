//! Decisions stay reachable after both history windows release their entries.

use avcode_engine::{EngineConfig, Script};
use avcode_events::{PermissionId, QuestionId, Seq, ThreadId};
use gpui_kit::component::ThemeMode;
use gpui_kit::{ListOffset, px, size};

use super::{Fixture, Result};

const SCRIPT: &str = "waiting-decisions";

pub(super) fn check() -> Result<()> {
    for count in [400, 5_000, 50_000] {
        exercise(count)?;
    }
    log::info!("Waiting decisions passed at 400, 5,000 and 50,000 entries from the live end.");
    Ok(())
}

fn exercise(count: usize) -> Result<()> {
    let config = EngineConfig::default().script(SCRIPT, Script::new().waiting_decisions(count));
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(760.)), ThemeMode::Light)?;
    let thread = fixture.start(SCRIPT, None)?;
    fixture.prompt("Keep working while the two prepared decisions wait")?;
    let (permission, permission_seq, question) = wait_for_tail(&mut fixture, &thread, count)?;
    fixture.update(|view, _, cx| view.snapshot_evict(&thread, cx))?;
    fixture.click("needs-you")?;
    fixture.wait("the evicted question in Needs you", |view| {
        view.waiting_question_for_snapshot(&thread, &question)
    })?;
    fixture.click("attention-open-question")?;
    fixture.wait("the full question from the saved entry", |view| {
        view.snapshot_question_text(0).is_some()
    })?;
    assert_history_released(&mut fixture, &permission, &question)?;
    if count == 5_000 {
        keep_form_while_paging(&mut fixture, &thread)?;
    }
    fixture.permission_ready()?;
    fixture.click(if count == 5_000 {
        "question-send"
    } else {
        "question-decline"
    })?;
    fixture.wait("the updated permission review after eviction", |view| {
        view.active_tab()
            .and_then(|tab| tab.permission_review(&permission))
            .is_some_and(|review| review.details.target == "printf second-version")
    })?;
    let version = fixture.read(|view| {
        view.active_tab()
            .and_then(|tab| tab.permission_evidence_version(&permission))
    });
    if version.is_none_or(|version| version <= permission_seq) {
        return Err("the late input did not receive a new evidence version".into());
    }
    fixture.permission_ready()?;
    fixture.click(if count == 5_000 {
        "permission-allow"
    } else {
        "permission-reject"
    })?;
    fixture.wait("the scripted turn to receive both decisions", |view| {
        view.delegation_summary(&thread).is_some_and(|summary| {
            summary.pending_permissions.is_empty() && summary.pending_questions.is_empty()
        })
    })
}

fn wait_for_tail(
    fixture: &mut Fixture,
    thread: &ThreadId,
    count: usize,
) -> Result<(PermissionId, Seq, QuestionId)> {
    fixture.wait("the live end beyond the waiting requests", |view| {
        view.active_tab()
            .and_then(|tab| tab.copy.borrow().last_seq())
            .is_some_and(|seq| seq.0 >= count as u64 + 4)
    })?;
    fixture
        .read(|view| {
            let summary = view.delegation_summary(thread)?;
            let permission = summary.pending_permissions.first()?;
            let question = summary.pending_questions.first()?;
            Some((permission.id.clone(), permission.seq, question.id.clone()))
        })
        .ok_or_else(|| "the two waiting requests were lost from the summary".into())
}

fn assert_history_released(
    fixture: &mut Fixture,
    permission: &PermissionId,
    question: &QuestionId,
) -> Result<()> {
    if fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            let live = tab.copy.borrow();
            live.pending_permission(permission).is_some()
                || live.pending_question(question).is_some()
        })
    }) {
        return Err("the newest history page still held one of the old requests".into());
    }
    Ok(())
}

fn keep_form_while_paging(fixture: &mut Fixture, thread: &ThreadId) -> Result<()> {
    let form = fixture
        .read(|view| view.snapshot_question_text(0))
        .ok_or("missing question editor")?;
    fixture.update(|_, window, cx| {
        form.update(cx, |input, cx| {
            input.set_value("keep my answer", window, cx)
        })
    })?;
    let list = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no list")?;
    for _ in 0..5 {
        list.pause_following_tail();
        list.scroll_to(ListOffset {
            item_ix: 2,
            offset_in_item: px(2.),
        });
        fixture.frame()?;
        fixture.update(|view, _, cx| view.load_older_near_top(thread, cx))?;
        fixture.wait("the older page", |view| {
            view.active_tab().is_some_and(|tab| !tab.history.waiting())
        })?;
    }
    let parked = fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.history.detached() && tab.history.has_newer())
            && view.snapshot_question_text(0).as_ref() == Some(&form)
    });
    let text = fixture.window(|_, cx| form.read(cx).value())?;
    if !parked || text.as_ref() != "keep my answer" {
        return Err("history eviction replaced the open question form or lost its answer".into());
    }
    Ok(())
}

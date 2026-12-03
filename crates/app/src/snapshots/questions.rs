//! Question scripts driven through the composer and the thread event path.

use std::path::Path;

use avcode_events::{QuestionOutcome, QuestionResponse};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Focusable as _, InputEvent as _, KeyDownEvent, Keystroke, Pixels, Size, px, size};

use super::{Fixture, Result, scenes};
use crate::thread::Item;

mod regressions;

pub(super) const GALLERY: &str = "questions";

const SCENES: &[&str] = &[
    "question-options",
    "question-group",
    "question-multi-select",
    "question-withdrawn",
    "question-secret",
    "question-native",
    "question-delegated",
    "question-resolved",
    "question-declined",
    "question-needs-you",
    "question-resolved-expanded",
];

pub(super) fn captures(
    requested: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    suffix: &str,
) -> Result<bool> {
    if requested != GALLERY && !SCENES.contains(&requested) {
        return Ok(false);
    }
    for &scene in SCENES
        .iter()
        .filter(|&&scene| requested == GALLERY || requested == scene)
    {
        for &(label, mode) in modes {
            let mut fixture = opened(scene, dimensions, mode)?;
            match scene {
                "question-resolved" | "question-resolved-expanded" => {
                    complete_group(&mut fixture)?;
                    wait_resolution(
                        &mut fixture,
                        &answered(&[
                            ("database", &["Postgres"], None),
                            ("project", &[], Some("Replay")),
                        ]),
                    )?;
                    fixture.permission_ready()?;
                    if scene == "question-resolved-expanded" {
                        let row = fixture
                            .read(|view| {
                                view.active_tab()?
                                    .copy
                                    .borrow()
                                    .items()
                                    .iter()
                                    .position(|item| matches!(item, Item::Question { .. }))
                            })
                            .ok_or("resolved question missing")?;
                        fixture.frame()?;
                        fixture.click(("disclose", row))?;
                    }
                }
                "question-declined" => {
                    fixture.click("question-decline")?;
                    wait_resolution(&mut fixture, &QuestionOutcome::Declined)?;
                    fixture.permission_ready()?;
                }
                "question-needs-you" => fixture.click("needs-you")?,
                _ => {}
            }
            let file = output.join(format!("{scene}-{label}-{suffix}.png"));
            fixture.save(&file)?;
            log::info!("saved {}", file.display());
        }
    }
    Ok(true)
}

fn opened(scene: &str, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let script = match scene {
        "question-resolved" | "question-resolved-expanded" => "question-group",
        "question-declined" | "question-needs-you" => "question-options",
        _ => scene,
    };
    let delay = if script == "question-withdrawn" {
        1.
    } else {
        0.
    };
    let mut fixture = Fixture::new(script, delay, dimensions, mode)?;
    fixture.prompt("Choose the settings for the replay project.")?;
    if script == "question-delegated" {
        enter_delegated(&mut fixture)?;
    }
    match script {
        "question-withdrawn" => wait_resolution(&mut fixture, &QuestionOutcome::Withdrawn)?,
        "question-secret" => fixture.wait("question notice", scenes::ended)?,
        _ => wait_card(&mut fixture)?,
    }
    fixture.permission_ready()?;
    Ok(fixture)
}

fn enter_delegated(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("delegation launch permission", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().pending_count() == 1)
    })?;
    fixture.permission_ready()?;
    fixture.window(|window, cx| window.press("cmd-1", cx))?;
    fixture.wait("waiting question in the delegated thread", |view| {
        waiting_delegation(view).is_some()
    })?;
    let item = fixture
        .read(waiting_delegation)
        .ok_or("delegated card missing")?;
    fixture.update(|view, _, cx| {
        if let Some(parent) = view.active_tab().map(|tab| tab.info.id.clone()) {
            view.reveal_conversation_item(&parent, item, false, cx);
        }
    })?;
    fixture.frame()?;
    fixture.click(("open-delegation", item))?;
    Ok(())
}

fn waiting_delegation(view: &crate::view::WorkspaceView) -> Option<usize> {
    let copy = view.active_tab()?.copy.borrow();
    copy.delegations.ordered().find_map(|(_, delegation)| {
        let child = view.delegation_summary(&delegation.link.as_ref()?.child)?;
        (!child.pending_questions.is_empty())
            .then_some(delegation.item)
            .flatten()
    })
}

fn wait_card(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("pending question", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy
                .borrow()
                .pending_decisions()
                .iter()
                .any(|id| matches!(id, crate::thread::questions::DecisionId::Question(_)))
        })
    })
}

fn wait_resolution(fixture: &mut Fixture, expected: &QuestionOutcome) -> Result<()> {
    fixture.wait("exact question resolution", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy.borrow().items().iter().any(|item| {
                matches!(item, Item::Question { outcome: Some(actual), .. } if actual == expected)
            })
        })
    })?;
    Ok(())
}

fn answered(responses: &[(&str, &[&str], Option<&str>)]) -> QuestionOutcome {
    QuestionOutcome::Answered {
        answers: responses
            .iter()
            .map(|(key, selected, text)| QuestionResponse {
                key: (*key).into(),
                selected: selected.iter().map(|label| (*label).to_owned()).collect(),
                text: text.map(str::to_owned),
            })
            .collect(),
    }
}

fn edit(fixture: &mut Fixture, field: usize, text: &str) -> Result<()> {
    let editor = fixture
        .read(|view| view.snapshot_question_text(field))
        .ok_or("question has no text editor")?;
    fixture.window(|window, cx| {
        editor.read(cx).focus_handle(cx).focus(window, cx);
        window.input(text, cx);
    })?;
    fixture.frame()?;
    Ok(())
}

fn visible(fixture: &mut Fixture, id: &str) -> Result<bool> {
    fixture.window(|window, _| {
        window
            .try_find(id.to_owned())
            .is_some_and(|target| target.visible())
    })
}

fn complete_group(fixture: &mut Fixture) -> Result<()> {
    fixture.click("question-option-0-0")?;
    fixture.frame()?;
    if visible(fixture, "question-step-next")? {
        fixture.click("question-step-next")?;
        fixture.frame()?;
    }
    edit(fixture, 1, "Replay")?;
    fixture.click("question-send")
}

pub(super) fn check() -> Result<()> {
    for &script in &SCENES[..7] {
        log::info!("Checking {script}");
        let mut fixture = opened(script, size(px(1080.), px(760.)), ThemeMode::Light)?;
        check_script(script, &mut fixture)?;
    }
    invalid_then_retry()?;
    withdrawn_from_queue()?;
    unopened_question_summary()?;
    regressions::check()?;
    log::info!("Question controls passed (7 scripts and 5 regression cases).");
    Ok(())
}

fn check_script(script: &str, fixture: &mut Fixture) -> Result<()> {
    match script {
        "question-options" => check_keyboard(fixture),
        "question-group" => {
            complete_group(fixture)?;
            wait_resolution(
                fixture,
                &answered(&[
                    ("database", &["Postgres"], None),
                    ("project", &[], Some("Replay")),
                ]),
            )
        }
        "question-multi-select" => preserve_draft(fixture),
        "question-native" => {
            if !fixture.window(|window, _| {
                window
                    .find("question-owner")
                    .label()
                    .is_some_and(|label| label.starts_with("Asked by subagent "))
            })? {
                return Err("the native subagent's name is missing from the question".into());
            }
            fixture.click("question-option-0-0")?;
            fixture.frame()?;
            fixture.click("question-send")?;
            wait_resolution(fixture, &answered(&[("database", &["Postgres"], None)]))?;
            assert_native_resolution(fixture)
        }
        "question-delegated" => {
            fixture.click("question-decline")?;
            wait_resolution(fixture, &QuestionOutcome::Declined)
        }
        "question-secret" => {
            if !visible(fixture, "question-notice")?
                || visible(fixture, "question-send")?
                || visible(fixture, "question-decline")?
            {
                return Err("a secret notice offered an answer control or was missing".into());
            }
            Ok(())
        }
        "question-withdrawn" => {
            if visible(fixture, "question-send")? || !fixture.read(scenes::ended) {
                return Err("a withdrawn question still offered Send answer".into());
            }
            Ok(())
        }
        _ => Err("unknown question script".into()),
    }
}

fn check_keyboard(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, cx| window.press("cmd-enter", cx))?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.find("question-send").disabled() == Some(true))? {
        return Err("Send answer was enabled with a required question empty".into());
    }
    fixture.click("question-option-0-0")?;
    fixture.window(|window, cx| {
        window.press("right", cx);
        window.press("space", cx);
        window.press("enter", cx);
    })?;
    fixture.frame()?;
    if !visible(fixture, "question-send")? {
        return Err("plain Return sent the question".into());
    }
    fixture.window(|window, cx| {
        let Ok(key) = Keystroke::parse_with_os("cmd-enter", cx.platform_info().os) else {
            return;
        };
        window.dispatch_event(
            KeyDownEvent {
                keystroke: key,
                is_held: true,
                prefer_character_input: false,
            }
            .to_platform_input(),
            cx,
        );
    })?;
    fixture.frame()?;
    if !visible(fixture, "question-send")? {
        return Err("held Command-Return sent a question".into());
    }
    fixture.window(|window, cx| window.press("cmd-enter", cx))?;
    wait_resolution(fixture, &answered(&[("database", &["SQLite"], None)]))
}

fn preserve_draft(fixture: &mut Fixture) -> Result<()> {
    let thread = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("question thread")?;
    fixture.click("question-option-0-0")?;
    fixture.click("question-option-0-2")?;
    edit(fixture, 0, "Docs")?;
    fixture.start("markdown-tour", None)?;
    fixture.open(&thread)?;
    fixture.permission_ready()?;
    fixture.click("question-send")?;
    wait_resolution(
        fixture,
        &answered(&[("checks", &["Tests", "Lint"], Some("Docs"))]),
    )
}

fn invalid_then_retry() -> Result<()> {
    let mut fixture = opened(
        "question-multi-select",
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    fixture.click("question-option-0-0")?;
    let editor = fixture
        .read(|view| view.snapshot_question_text(0))
        .ok_or("missing free-text field")?;
    fixture.window(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_value("x".repeat(16 * 1024 + 1), window, cx);
        });
    })?;
    fixture.frame()?;
    fixture.click("question-send")?;
    fixture.wait("the engine to reject the oversized answer", |view| {
        view.snapshot_question_notice()
            .is_some_and(|notice| notice.contains("couldn’t use"))
    })?;
    fixture.window(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_value("Docs", window, cx);
        });
    })?;
    fixture.frame()?;
    fixture.click("question-send")?;
    wait_resolution(
        &mut fixture,
        &answered(&[("checks", &["Tests"], Some("Docs"))]),
    )
}

fn withdrawn_from_queue() -> Result<()> {
    use avcode_events::{
        PermissionId, PermissionOption, PermissionOptionId, PermissionOptionKind, Question,
        QuestionId, QuestionRequest, ThreadEvent, ToolCallId,
    };

    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let id = QuestionId("withdrawn".into());
    super::thread_setup::timeline::apply(
        &mut fixture,
        vec![
            ThreadEvent::UserMessage {
                text: "Review the settings.".into(),
            },
            ThreadEvent::QuestionRequested {
                id: id.clone(),
                question: QuestionRequest {
                    questions: vec![Question {
                        key: "project".into(),
                        text: "Which project?".into(),
                        free_text: true,
                        required: true,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            },
            ThreadEvent::PermissionRequest {
                id: PermissionId::new("next"),
                tool_call: ToolCallId::new("next"),
                options: vec![PermissionOption {
                    id: PermissionOptionId::new("continue"),
                    label: "Allow once".into(),
                    kind: PermissionOptionKind::AllowOnce,
                }],
                grant: None,
                target: None,
                subagent: None,
            },
        ],
    )?;
    mixed_queue_summary(&mut fixture, Some(id.clone()))?;
    fixture.permission_ready()?;
    if !visible(&mut fixture, "question-send")? || visible(&mut fixture, "permission-decision")? {
        return Err("the mixed queue did not start on the older question".into());
    }
    super::thread_setup::timeline::apply(
        &mut fixture,
        vec![ThreadEvent::QuestionResolved {
            id,
            outcome: QuestionOutcome::Withdrawn,
        }],
    )?;
    mixed_queue_summary(&mut fixture, None)?;
    fixture.frame()?;
    if !visible(&mut fixture, "question-decision")? || visible(&mut fixture, "permission-decision")?
    {
        return Err("the withdrawn question exposed another answer control immediately".into());
    }
    fixture
        .cx
        .advance_clock(crate::view::permissions::SETTLING_TIME);
    fixture.frame()?;
    if !fixture.window(|window, _| {
        window
            .try_find("permission-continue")
            .is_some_and(|button| button.visible() && button.disabled() == Some(true))
    })? {
        return Err("the next request was answerable before its own settling time".into());
    }
    Ok(())
}

fn mixed_queue_summary(
    fixture: &mut Fixture,
    question: Option<avcode_events::QuestionId>,
) -> Result<()> {
    use avcode_events::{
        EngineEvent, PendingPermissionSummary, PendingQuestionSummary, PermissionId,
        PermissionOption, PermissionOptionId, PermissionOptionKind, Seq, ToolCallId,
    };
    let mut summary = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            view.delegation_summary(&tab.info.id).cloned()
        })
        .ok_or("missing mixed queue thread")?;
    summary.pending_questions = question
        .into_iter()
        .map(|id| PendingQuestionSummary {
            id,
            title: "Project".into(),
            seq: Seq(2),
            subagent: None,
        })
        .collect();
    summary.pending_permissions = vec![PendingPermissionSummary {
        id: PermissionId::new("next"),
        tool_call: ToolCallId::new("next"),
        title: "Continue".into(),
        seq: Seq(3),
        subagent: None,
        options: vec![PermissionOption {
            id: PermissionOptionId::new("continue"),
            label: "Allow once".into(),
            kind: PermissionOptionKind::AllowOnce,
        }],
    }];
    fixture.update(|view, window, cx| {
        view.apply_batch(
            vec![EngineEvent::ThreadSummaryChanged { summary }],
            window,
            cx,
        );
    })
}

fn unopened_question_summary() -> Result<()> {
    use avcode_engine::{EngineConfig, Script};
    use avcode_events::{Question, QuestionRequest};
    use std::time::Duration;

    const SCRIPT: &str = "question-attention-preview";
    const TEXT: &str = "Which replay project should run?";
    let script = Script::new().ask_question(
        Duration::ZERO,
        QuestionRequest {
            title: Some("Project selection".into()),
            questions: vec![Question {
                key: "project".into(),
                text: TEXT.into(),
                free_text: true,
                required: true,
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script(SCRIPT, script),
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    let thread = fixture.start(SCRIPT, None)?;
    fixture.prompt("Pick a project.")?;
    fixture.wait("saved question summary", |view| {
        view.snapshot_attention_count() == 1
    })?;
    fixture.update(|view, _, _| view.unload_active_thread())?;
    fixture.frame()?;
    fixture.click("needs-you")?;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        fixture.frame()?;
        if fixture.window(|window, _| {
            window
                .try_find("attention-question-text")
                .is_some_and(|row| row.label() == Some(TEXT))
        })? {
            break;
        }
        if std::time::Instant::now() >= deadline {
            return Err("the unopened question did not show its saved text".into());
        }
    }
    fixture.click("attention-open-question")?;
    wait_card(&mut fixture)?;
    if !fixture.read(|view| view.active_tab().is_some_and(|tab| tab.info.id == thread)) {
        return Err("Open thread did not open the question’s thread".into());
    }
    Ok(())
}

fn assert_native_resolution(fixture: &mut Fixture) -> Result<()> {
    let rendered = fixture.read(|view| {
        let tab = view.active_tab()?;
        let copy = tab.copy.borrow();
        let native = copy.native.get("schema-review")?;
        Some(native.timeline.items().iter().any(|item| {
            matches!(
                item,
                Item::Question {
                    outcome: Some(QuestionOutcome::Answered { .. }),
                    ..
                }
            )
        }))
    });
    if rendered != Some(true) {
        return Err("the native timeline did not receive its question resolution".into());
    }
    Ok(())
}

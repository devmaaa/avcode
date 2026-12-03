//! Requests at the engine's text limits leave the decision controls in reach.

use std::path::Path;
use std::time::Duration;

use avcode_engine::{
    EngineConfig, PermissionDetails, Script, ScriptDelegation, ScriptDelegationMatch, ScriptTool,
};
use avcode_events::{
    Delegate, DelegationCall, Harness, PermissionMode, PermissionOption, PermissionOptionId,
    PermissionOptionKind as Choice, Question, QuestionOption, QuestionRequest, ThreadEvent,
    ToolCall, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use crate::snapshots::{Fixture, Result};
use crate::theme::scale::typography;
use crate::thread::questions::DecisionId;

pub(in crate::snapshots::dock) mod grant;
pub(in crate::snapshots) mod review_rows;

const SCRIPT: &str = "deck-limit";
const FOLDER: &str = "/prepared/replay/calibration reports and deployment notes";
const NARROWING: &str = "Narrowed from Full access because the parent runs in Ask.";
// Tool fields without a smaller provider limit share the 1 MiB transport
// line with their enclosing record. Leave room for that envelope.
const TOOL_TEXT: usize = 1024 * 1024 - 512;
const COMMAND_BYTES: usize = 4096;
const PATH_BYTES: usize = 4096;
const TOOL_TITLE_FRAGMENT: &str = "Review the prepared replay report and its saved results.\n";
const QUESTION_BYTES: usize = 128 * 1024;

pub(super) const SCENES: &[&str] = &[
    "limit-grant",
    "limit-grant-attention",
    "limit-command",
    "limit-tool-title",
    "limit-path",
    "limit-url",
    "limit-question-title",
    "limit-question-prompt",
    "limit-question-option",
    "limit-launch",
    "limit-input-line",
    "limit-input-line-16k",
];

/// The one-line inputs are checked at the smallest window and at 1280×800.
pub(super) fn sized(scene: &str, label: &str) -> bool {
    !scene.starts_with("limit-input-line") || matches!(label, "670x440" | "1280x800")
}

pub(super) fn exercise(scene: &str, dimensions: Size<Pixels>) -> Result<()> {
    if scene == "limit-grant-attention" {
        return grant::attention(dimensions);
    }
    let mut fixture = prepared(scene, dimensions, ThemeMode::Light)?;
    let is_question = scene.starts_with("limit-question-");
    let (card, body) = if is_question {
        ("question-decision", "question-scrollbox")
    } else {
        ("permission-decision", "permission-review-scrollbox")
    };
    let refuse = refusal(&mut fixture, is_question)?;
    super::stable(&mut fixture)?;
    check_geometry(&mut fixture, card, body, &refuse, px(1.))?;
    if !is_question {
        if scene.starts_with("limit-input-line") {
            let opening = review_rows::open(&mut fixture)?;
            super::stable(&mut fixture)?;
            review_rows::responsive(&mut fixture, scene, opening)?;
            if scene == "limit-input-line" && dimensions.width == px(670.) {
                review_rows::review_contract(scene, dimensions)?;
            }
        } else {
            open_folded(&mut fixture)?;
            super::stable(&mut fixture)?;
        }
    }
    let four_lines = typography::BODY.line_height * 4.;
    check_geometry(&mut fixture, card, body, &refuse, four_lines)?;
    if scene == "limit-question-title" {
        assert_question_title_in_body(&mut fixture)?;
    }
    if scene == "limit-launch" {
        super::launch_contents(&mut fixture)?;
        grant::alignment(&mut fixture, "permission-review-title")?;
    }
    if scene == "limit-tool-title" {
        let title = format!(
            "Harness title · {}",
            repeat_to(TOOL_TITLE_FRAGMENT, TOOL_TEXT)
        );
        fixture.window(|window, cx| {
            super::assert_wrapped(
                window,
                cx,
                "permission-harness-title",
                &title,
                typography::STAMP,
                FontWeight::NORMAL,
            )
        })??;
    }
    if is_question {
        answer_question(&mut fixture)?;
    } else {
        allow(&mut fixture, scene == "limit-grant")?;
    }
    let mut refuse_fixture = prepared(scene, dimensions, ThemeMode::Light)?;
    let refuse = refusal(&mut refuse_fixture, is_question)?;
    refuse_fixture.click(refuse)?;
    resolved(&mut refuse_fixture, is_question)
}

pub(in crate::snapshots) fn captures(
    scene: &str,
    themes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    path: &Path,
    size: &str,
) -> Result<bool> {
    if scene == "limit-grant-attention"
        || (scene != "limit-launch-context" && !SCENES.contains(&scene))
    {
        return Ok(false);
    }
    for &(label, theme) in themes {
        let mut fixture = prepared(scene, dimensions, theme)?;
        fixture.save(&path.join(format!("{scene}-{label}-{size}.png")))?;
        if scene == "limit-launch-context" {
            scroll_to_end(&mut fixture, "permission-review-scrollbox")?;
            fixture.save(&path.join(format!("{scene}-end-{label}-{size}.png")))?;
        }
    }
    Ok(true)
}

pub(in crate::snapshots) fn launch_context(dimensions: Size<Pixels>) -> Result<()> {
    let mut fixture = prepared("limit-launch-context", dimensions, ThemeMode::Light)?;
    super::launch_contents(&mut fixture)?;
    fixture.window(|window, _| {
        let folder_line = window.find("permission-review-folder");
        let narrowing = window.find("permission-review-narrowing");
        if folder_line.label() != Some(&format!("Folder: {}", folder(false)))
            || narrowing.label() != Some(NARROWING)
        {
            return Err("the first launch request lacked its working folder or narrowing".into());
        }
        Ok(())
    })?
}

fn prepared(scene: &str, dimensions: Size<Pixels>, theme: ThemeMode) -> Result<Fixture> {
    let launch = scene.starts_with("limit-launch");
    let question = scene.starts_with("limit-question-");
    let mut config = EngineConfig::default().script_delay_factor(0.);
    let script = if launch {
        let (input, model) = launch_input(scene == "limit-launch");
        config = config.delegation_script(Harness::Codex, model, Script::new());
        launch_script(input)
    } else if question {
        Script::new().ask_question(Duration::ZERO, question_at_limit(scene)?)
    } else {
        permission_script(scene)
    };
    let mut fixture = Fixture::with_config(config.script(SCRIPT, script), dimensions, theme)?;
    if launch {
        fixture.update(|view, _, cx| {
            view.start_prepared(
                SCRIPT,
                None,
                Some(folder(scene == "limit-launch").into()),
                cx,
            );
        })?;
        fixture.wait("the prepared parent thread", |view| {
            view.active_tab()
                .is_some_and(crate::thread_tab::ThreadTab::ready)
        })?;
    } else {
        fixture.start(SCRIPT, None)?;
    }
    if question {
        fixture.prompt("Review the prepared question.")?;
        fixture.wait("the question at its text limit", |view| {
            view.active_tab().is_some_and(|tab| {
                tab.decisions.order().iter().any(|decision| {
                    matches!(decision, DecisionId::Question(id) if view.waiting_question_for_snapshot(&tab.info.id, id))
                })
            })
        })?;
    } else {
        super::super::waiting(&mut fixture)?;
        let id = super::super::deck::first(&mut fixture)?;
        fixture.wait("the full saved tool input", |view| {
            view.active_tab()
                .and_then(|tab| tab.permission_review(&id))
                .is_some_and(|review| {
                    review
                        .blocked_as(crate::permission::allow_rule::Shown::Whole)
                        .is_none()
                })
        })?;
    }
    fixture.permission_ready()?;
    Ok(fixture)
}

fn permission_script(scene: &str) -> Script {
    let (kind, input) = match scene {
        "limit-command" => (ToolKind::Execute, Some(raw_command())),
        "limit-input-line" => (ToolKind::Execute, Some(review_rows::one_line(TOOL_TEXT))),
        "limit-input-line-16k" => (ToolKind::Execute, Some(review_rows::one_line(16 * 1024))),
        "limit-path" => (ToolKind::Read, Some(path_input())),
        "limit-url" => (ToolKind::Fetch, Some(url_input())),
        _ => (ToolKind::Execute, Some(r#"{"command":"ls"}"#.into())),
    };
    let title = if scene == "limit-tool-title" {
        repeat_to(TOOL_TITLE_FRAGMENT, TOOL_TEXT)
    } else {
        "Review the prepared report".into()
    };
    let id = ToolCallId::new(SCRIPT);
    let mut call = ToolCall::new(id.clone(), title, kind);
    call.raw_input = input;
    let grant = (scene == "limit-grant").then(grant_key);
    let target = network_host(scene);
    Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permission_with_details(
            Duration::ZERO,
            id,
            choices(grant.is_some()),
            PermissionDetails {
                kind,
                grant,
                target,
                ..Default::default()
            },
        )
}

fn path_input() -> String {
    let prefix = "/workspace/";
    let path = format!(
        "{prefix}{}",
        repeat_to("reports/", PATH_BYTES - prefix.len())
    );
    serde_json::json!({ "file_path": path }).to_string()
}

fn network_host(scene: &str) -> Option<avcode_events::PermissionTarget> {
    (scene == "limit-url").then(|| avcode_events::PermissionTarget::NetworkHost {
        host: host_at_limit(),
    })
}

fn host_at_limit() -> String {
    let label = "a".repeat(63);
    format!("{label}.{label}.{label}.{}", "b".repeat(61))
}

fn url_input() -> String {
    const INLINE_BYTES: usize = 64 * 1024;
    let prefix = format!("https://{}/", host_at_limit());
    let used = serde_json::json!({ "url": prefix }).to_string().len();
    let url = prefix + &repeat_to("prepared-replay/report/", INLINE_BYTES - used);
    serde_json::json!({ "url": url }).to_string()
}

fn raw_command() -> String {
    serde_json::json!({ "command": repeat_to("printf step; ", COMMAND_BYTES) }).to_string()
}

fn grant_key() -> String {
    format!(
        "Bash {}",
        repeat_to("printf step; ", COMMAND_BYTES - "Bash ".len())
    )
}

fn repeat_to(text: &str, bytes: usize) -> String {
    // The prepared fragments are ASCII, so the final fragment can be cut at
    // an exact byte boundary without splitting a character.
    let mut result = text.repeat(bytes.div_ceil(text.len()));
    result.truncate(bytes);
    result
}

fn choices(grant: bool) -> Vec<PermissionOption> {
    [
        ("allow", Choice::AllowOnce),
        ("always", Choice::AllowAlways),
        ("deny", Choice::RejectOnce),
    ]
    .into_iter()
    .filter(|(_, kind)| grant || *kind != Choice::AllowAlways)
    .map(|(id, kind)| PermissionOption {
        id: PermissionOptionId::new(id),
        label: repeat_to("Harness choice ", 4096),
        kind,
    })
    .collect()
}

fn launch_input(maximum: bool) -> (Delegate, String) {
    let title = repeat_to(
        "Review the delegation recovery and permission timeline ",
        120,
    );
    let task = if maximum {
        repeat_to(
            "Check the replay order and describe the first gap.\n",
            16 * 1024,
        )
    } else {
        "Check the replay order and report back.".into()
    };
    let model = if maximum {
        repeat_to("prepared-replay-", 200)
    } else {
        "prepared-replay".into()
    };
    (
        Delegate {
            client_request_id: SCRIPT.into(),
            title: Some(title),
            task,
            harness: Some(Harness::Codex),
            model: Some(model.clone()),
            permission_mode: Some(PermissionMode::FullAccess),
        },
        model,
    )
}

fn launch_script(input: Delegate) -> Script {
    Script::new()
        .delegation(ScriptDelegation::Submit {
            bind: SCRIPT.into(),
            tool: ScriptTool::Call(DelegationCall::Delegate(input)),
        })
        .delegation(ScriptDelegation::Branch {
            bind: SCRIPT.into(),
            outcome: ScriptDelegationMatch::Success,
            matched: Vec::new(),
            otherwise: Vec::new(),
        })
        .on_wake(Script::new())
}

fn folder(maximum: bool) -> String {
    let length = if maximum { 4096 } else { 165 };
    format!(
        "{FOLDER}/{}",
        repeat_to("check the sequence/", length - FOLDER.len() - 1)
    )
}

fn question_at_limit(scene: &str) -> Result<QuestionRequest> {
    let mut request = QuestionRequest {
        title: Some("Prepared question".into()),
        questions: vec![Question {
            key: "review".into(),
            text: "Which report should be kept?".into(),
            options: vec![QuestionOption {
                label: "Keep the report".into(),
                description: None,
            }],
            required: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let budget = QUESTION_BYTES - serde_json::to_vec(&request)?.len();
    let field = match scene {
        "limit-question-title" => request.title.as_mut().ok_or("missing prepared title")?,
        "limit-question-option" => &mut request.questions[0].options[0].label,
        _ => &mut request.questions[0].text,
    };
    *field = repeat_to("Review the prepared replay report ", budget + field.len());
    if serde_json::to_vec(&request)?.len() != QUESTION_BYTES {
        return Err("the prepared question missed the engine budget".into());
    }
    Ok(request)
}

fn check_geometry(
    fixture: &mut Fixture,
    card: &str,
    body: &str,
    refuse: &str,
    minimum_body: Pixels,
) -> Result<()> {
    fixture.window(|window, _| {
        let card = window.find(card.to_owned()).bounds();
        let body = window.find(body.to_owned()).bounds();
        let head = window.find("deck-header").bounds();
        let choices = window.find("deck-choices").bounds();
        let action = window.find(refuse.to_owned());
        let inside = crate::composer::deck::fit::inside;
        if body.size.height < minimum_body
            || !inside(head, card)
            || !inside(choices, card)
            || !inside(action.bounds(), choices)
            || !action.visible()
            || head.bottom() > body.top()
            || body.bottom() > choices.top()
        {
            return Err(format!(
                "request lost its review room or controls: {card:?} {head:?} {body:?} {choices:?}"
            )
            .into());
        }
        Ok(())
    })?
}

fn open_folded(fixture: &mut Fixture) -> Result<()> {
    let disclosure = fixture.window(|window, _| {
        ["permission-expand-target", "delegation-assignment-preview"]
            .into_iter()
            .find(|id| {
                window
                    .try_find(*id)
                    .is_some_and(|button| button.expanded() == Some(false))
            })
    })?;
    if let Some(disclosure) = disclosure {
        fixture.click(disclosure)?;
        fixture.permission_ready()?;
    }
    Ok(())
}

fn assert_question_title_in_body(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, _| {
        let title = window.find("question-title").bounds();
        let body = window.find("question-scrollbox").bounds();
        if title.size.height <= body.size.height || title.top() < body.top() {
            return Err("the question title was cut or drawn outside the body".into());
        }
        Ok(())
    })?
}

fn allow(fixture: &mut Fixture, grant: bool) -> Result<()> {
    let button = choice(
        fixture,
        if grant {
            Choice::AllowAlways
        } else {
            Choice::AllowOnce
        },
    )?;
    if fixture.window(|window, _| window.find(button.clone()).disabled())? != Some(true) {
        return Err("an overflowing review offered Allow before scrolling".into());
    }
    if grant {
        let grant = grant_key();
        grant::controls(fixture, "permission-decision", &button)?;
        grant::alignment(fixture, "permission-harness-title")?;
        let scope = format!("Allow exact command “{grant}” in this thread");
        fixture.window(|window, cx| {
            super::assert_wrapped(
                window,
                cx,
                "permission-grant-scope",
                &scope,
                typography::CAPTION,
                FontWeight::NORMAL,
            )
        })??;
    }
    scroll_to_end(fixture, "permission-review-scrollbox")?;
    if fixture.window(|window, _| window.find(button.clone()).disabled())? == Some(true) {
        return Err("Allow stayed disabled after reading to the end".into());
    }
    super::stable(fixture)?;
    let id = super::super::deck::first(fixture)?;
    fixture.click(button)?;
    fixture.frame()?;
    if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
        return Err("the Allow control did not send the read request".into());
    }
    resolved(fixture, false).map_err(|error| {
        let notice = fixture.read(crate::view::WorkspaceView::snapshot_composer_notice);
        format!("{error}; after sending Allow the composer shows {notice:?}").into()
    })
}

fn choice(fixture: &mut Fixture, option: Choice) -> Result<String> {
    super::choice_id(fixture, option).ok_or_else(|| format!("the request lacked {option:?}").into())
}

fn refusal(fixture: &mut Fixture, question: bool) -> Result<String> {
    if question {
        Ok("question-decline".to_owned())
    } else {
        choice(fixture, Choice::RejectOnce)
    }
}

fn answer_question(fixture: &mut Fixture) -> Result<()> {
    scroll_to_end(fixture, "question-scrollbox")?;
    super::super::press(fixture, &["1"])?;
    fixture.frame()?;
    fixture.click("question-send")?;
    resolved(fixture, true)
}

fn scroll_to_end(fixture: &mut Fixture, body: &str) -> Result<()> {
    fixture.window(|window, cx| {
        window.scroll(
            body.to_owned(),
            ScrollDelta::Pixels(point(px(0.), px(-10_000_000.))),
            cx,
        );
    })?;
    fixture.permission_ready()
}

fn resolved(fixture: &mut Fixture, question: bool) -> Result<()> {
    fixture.wait("the prepared request to be answered", |view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            if question {
                !copy
                    .pending_decisions()
                    .iter()
                    .any(|decision| matches!(decision, DecisionId::Question(_)))
            } else {
                copy.pending_count() == 0
            }
        })
    })
}

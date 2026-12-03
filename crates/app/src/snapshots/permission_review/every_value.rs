//! Every text the permission surfaces draw (the native timeline's card, the
//! Decision Deck and Needs you) for prepared requests whose every field
//! from the harness carries a character no font on this machine draws. The
//! window's text system records every line it shapes; a line holding such
//! a character raw reached the screen outside the reviewed-value drawing
//! (which spells it as its code point), and fails the check.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use avcode_engine::{EngineConfig, PermissionDetails, Script};
use avcode_events::{
    Location, NativeSubagentItem, PermissionDescription, PermissionOption, PermissionOptionId,
    PermissionOptionKind, PermissionTarget, SubagentStatus, ThreadEvent, ToolCall, ToolCallContent,
    ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::{Fixture, Result};
use crate::thread::questions::DecisionId;

const SCRIPT: &str = "every-value";
const AGENT: &str = "every-value-agent";
/// Each field its own character from Egyptian Hieroglyphs Extended-A
/// (Unicode 16), which no font on this machine covers.
const FIRST: u32 = 0x13460;
const LAST: u32 = 0x1347f;

fn probe(index: u32) -> char {
    char::from_u32(FIRST + index).unwrap_or('\u{fffd}')
}

fn missing(text: &str) -> bool {
    text.chars().any(|c| (FIRST..=LAST).contains(&u32::from(c)))
}

/// A shaped line: its text, its size and its fonts, so that the same text
/// shaped elsewhere in another face is a different line.
type Shaped = (String, u32, Vec<usize>);

static SHAPED: Mutex<Vec<Shaped>> = Mutex::new(Vec::new());

/// The platform text system, recording every line that holds a probe.
struct Recording(Arc<dyn PlatformTextSystem>);

impl PlatformTextSystem for Recording {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui_kit::Result<()> {
        self.0.add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.0.all_font_names()
    }
    fn font_id(&self, descriptor: &Font) -> gpui_kit::Result<FontId> {
        self.0.font_id(descriptor)
    }
    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.0.prewarm_fonts(font_ids);
    }
    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.0.font_metrics(font_id)
    }
    fn typographic_bounds(
        &self,
        font_id: FontId,
        glyph_id: GlyphId,
    ) -> gpui_kit::Result<Bounds<f32>> {
        self.0.typographic_bounds(font_id, glyph_id)
    }
    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> gpui_kit::Result<Size<f32>> {
        self.0.advance(font_id, glyph_id)
    }
    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.0.glyph_for_char(font_id, ch)
    }
    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> gpui_kit::Result<Bounds<DevicePixels>> {
        self.0.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> gpui_kit::Result<(Size<DevicePixels>, Vec<u8>)> {
        self.0.rasterize_glyph(params, raster_bounds)
    }
    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        if missing(text)
            && let Ok(mut shaped) = SHAPED.lock()
        {
            let fonts = runs.iter().map(|run| run.font_id.0).collect();
            shaped.push((text.to_owned(), f32::from(font_size).to_bits(), fonts));
        }
        self.0.layout_line(text, font_size, runs)
    }
    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.0.recommended_rendering_mode(font_id, font_size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.0.glyph_dilation_for_color(color)
    }
}

fn record(inner: Arc<dyn PlatformTextSystem>) -> Arc<dyn PlatformTextSystem> {
    Arc::new(Recording(inner))
}

pub(super) fn check() -> Result<()> {
    super::super::WRAP_TEXT.with(|wrap| wrap.set(Some(record)));
    let result = walk();
    super::super::WRAP_TEXT.with(|wrap| wrap.set(None));
    let surfaces = result?;
    log::info!(
        "Every value: {surfaces} surfaces drew every field of the prepared requests through \
         the reviewed-value drawing; no line shaped beside the control run held a character \
         without a glyph."
    );
    Ok(())
}

fn walk() -> Result<usize> {
    let mut surfaces = 0;
    for request in [Request::Subagent, Request::Described, Request::Launch] {
        let control = run(request, false)?;
        let shown = run(request, true)?;
        for ((surface, seen), (_, before)) in shown.iter().zip(&control) {
            let leaked: Vec<_> = seen
                .shaped
                .iter()
                .filter(|line| !before.shaped.contains(line))
                // The line wrapper measures each character alone; every
                // prepared value is longer than one character.
                .filter(|(text, ..)| text.chars().count() > 1)
                .map(|(text, ..)| text.clone())
                .collect();
            if !leaked.is_empty() || !seen.observed.is_empty() {
                return Err(format!(
                    "{request:?} on {surface}: drawn outside the reviewed-value drawing: \
                     shaped {leaked:?}, observed in a card {:?}",
                    seen.observed
                )
                .into());
            }
            let absent: Vec<_> = request
                .fields(surface)
                .iter()
                .filter(|&&index| !seen.spelled.contains(&probe(index)))
                .map(|&index| probe(index))
                .collect();
            if !absent.is_empty() {
                return Err(format!(
                    "{request:?} on {surface}: the card did not spell {absent:?}; drew {:?}",
                    seen.drawn
                )
                .into());
            }
            surfaces += 1;
        }
    }
    Ok(surfaces)
}

#[derive(Clone, Copy, Debug)]
enum Request {
    /// A native subagent's command with a grant, from a thread in a folder.
    Subagent,
    /// A tool the harness names, with its scope and a grant.
    Described,
    /// A delegated launch: its title, model, folder and assignment.
    Launch,
}

impl Request {
    fn surfaces(self) -> &'static [&'static str] {
        match self {
            Self::Subagent => &["deck", "needs-you", "native"],
            Self::Described | Self::Launch => &["deck", "needs-you"],
        }
    }

    /// The probes each surface must spell through the reviewed-value
    /// drawing or the review rows.
    fn fields(self, surface: &str) -> Vec<u32> {
        match (self, surface) {
            // Requester, title, command, raw field, location, content,
            // grant folder.
            (Self::Subagent, "needs-you") => vec![0, 1, 2, 3, 4, 5, 7, 9],
            (Self::Subagent, _) => vec![0, 1, 2, 3, 4, 5, 7],
            // Identity, scope, title, raw input, grant (and the folder).
            (Self::Described, "needs-you") => vec![10, 11, 12, 13, 14, 9],
            (Self::Described, _) => vec![10, 11, 12, 13, 14],
            // Model, the launch folder (the parent's), title, assignment.
            (Self::Launch, _) => vec![15, 9, 17, 18],
        }
    }
}

/// What one surface drew of the prepared values.
struct Seen {
    /// Every line shaped so far that holds a probe raw.
    shaped: Vec<Shaped>,
    /// Observed texts inside a card that hold a probe raw.
    observed: Vec<String>,
    /// Probes the reviewed-value drawing and the review rows spelled.
    spelled: Vec<char>,
    drawn: Vec<String>,
}

fn run(request: Request, ask: bool) -> Result<Vec<(&'static str, Seen)>> {
    if let Ok(mut shaped) = SHAPED.lock() {
        shaped.clear();
    }
    let folder = format!("/w/{}", probe(9));
    let (config, ready): (EngineConfig, fn(&crate::view::WorkspaceView) -> bool) = match request {
        Request::Subagent => (config(subagent_request(ask)), has_agent),
        Request::Described => (config(described_request(ask)), has_call),
        // The launch's own row in the parent's timeline comes with its
        // request: the control makes the same request and refuses it.
        Request::Launch => (launch_config(), has_launch),
    };
    let refused = matches!(request, Request::Launch) && !ask;
    let mut fixture = prepared(config, &folder, ask || refused, ready)?;
    if refused {
        let reject = fixture.window(|window, _| {
            ["permission-reject", "permission-refuse", "permission-deny"]
                .into_iter()
                .find(|id| window.try_find(*id).is_some())
        })?;
        fixture.click(reject.ok_or("the launch request had no way to refuse it")?)?;
        fixture.wait("the refused launch", |view| {
            view.active_tab()
                .is_some_and(|tab| tab.decisions.order().is_empty())
        })?;
        fixture.frame()?;
    }
    let thread = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no prepared thread")?;
    let mut seen = Vec::new();
    for &surface in request.surfaces() {
        match surface {
            "native" => {
                fixture.update(|view, window, cx| {
                    view.select_thread(&thread, window, cx);
                })?;
                fixture.frame()?;
                fixture.update(|view, window, cx| {
                    view.open_native(&thread, AGENT, None, window, cx);
                })?;
                fixture.frame()?;
            }
            // With nothing waiting there is no Needs you page to open: the
            // control keeps what the thread already drew.
            "needs-you" if ask => {
                fixture.click("needs-you")?;
                fixture.wait("Needs you reviews", |view| {
                    view.snapshot_attention_reviews_ready()
                })?;
                fixture.frame()?;
            }
            _ => {}
        }
        if ask {
            fixture.permission_ready()?;
        }
        seen.push((surface, surface_seen(&mut fixture)?));
    }
    Ok(seen)
}

fn options() -> Vec<PermissionOption> {
    [
        ("allow", PermissionOptionKind::AllowOnce),
        ("allow-thread", PermissionOptionKind::AllowAlways),
        ("refuse", PermissionOptionKind::RejectOnce),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (id, kind))| PermissionOption {
        id: PermissionOptionId::new(id),
        label: format!("Choice {}", probe(20 + index as u32)),
        kind,
    })
    .collect()
}

/// A native subagent's command, with a grant, from a thread in a folder.
fn subagent_request(ask: bool) -> Script {
    let command = format!("cat {}", probe(2));
    let id = ToolCallId::new("every-value-call");
    let mut call = ToolCall::new(id.clone(), format!("Read {}", probe(1)), ToolKind::Execute);
    call.raw_input = Some(
        serde_json::json!({ "command": command, "note": format!("memo {}", probe(3)) }).to_string(),
    );
    call.locations = vec![Location {
        path: format!("/w/{}", probe(4)),
        line: Some(3),
    }];
    call.content = vec![ToolCallContent::Text {
        text: format!("note {}", probe(5)),
    }];
    let grant = serde_json::json!(["codex-command", format!("/w/{}", probe(7)), command]);
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::ToolCall(ToolCall::new(
                ToolCallId::new(AGENT),
                format!("Agent {}", probe(8)),
                ToolKind::Other,
            )),
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::Subagent {
                id: AGENT.into(),
                title: Some(format!("Agent {}", probe(0))),
                status: SubagentStatus::Started,
                parent: None,
                tool_call: Some(ToolCallId::new(AGENT)),
            },
        )
        .emit(
            Duration::ZERO,
            ThreadEvent::NativeSubagentEntry {
                owning_turn_start: None,
                id: AGENT.into(),
                item: NativeSubagentItem::ToolCall(call),
            },
        );
    if ask {
        script.ask_permission_with_details(
            Duration::ZERO,
            id,
            options(),
            PermissionDetails {
                kind: ToolKind::Execute,
                subagent: Some(AGENT.into()),
                target: Some(PermissionTarget::CommandLine { command }),
                grant: Some(grant.to_string()),
                ..PermissionDetails::default()
            },
        )
    } else {
        // The control keeps the turn waiting, as a request does, on a
        // question of avcode's own words.
        script.ask_question(Duration::ZERO, control_question())
    }
}

/// A tool the harness names (`PermissionTarget::Review`), with a scope and
/// a grant for the tool.
fn described_request(ask: bool) -> Script {
    let id = ToolCallId::new("every-value-described");
    let mut call = ToolCall::new(id.clone(), format!("Use {}", probe(12)), ToolKind::Other);
    call.raw_input = Some(serde_json::json!({ "path": format!("docs {}", probe(13)) }).to_string());
    let script = Script::new().emit(Duration::ZERO, ThreadEvent::ToolCall(call));
    if !ask {
        return script.ask_question(Duration::ZERO, control_question());
    }
    script.ask_permission_with_details(
        Duration::ZERO,
        id,
        options(),
        PermissionDetails {
            kind: ToolKind::Other,
            target: Some(PermissionTarget::Review {
                description: PermissionDescription::Described {
                    tool: format!("mcp__files__{}", probe(10)),
                },
                scope: Some(format!("scope {}", probe(11))),
                target: None,
            }),
            grant: Some(format!("mcp__files__{}", probe(14))),
            ..PermissionDetails::default()
        },
    )
}

/// A delegated launch whose title, model, folder and assignment are all
/// the harness's.
fn launch_config() -> EngineConfig {
    use avcode_engine::{ScriptDelegation, ScriptDelegationMatch, ScriptTool};
    use avcode_events::{Delegate, DelegationCall, Harness, PermissionMode};
    let model = format!("gpt {}", probe(15));
    let script = Script::new()
        .delegation(ScriptDelegation::Submit {
            bind: SCRIPT.into(),
            tool: ScriptTool::Call(DelegationCall::Delegate(Delegate {
                client_request_id: SCRIPT.into(),
                title: Some(format!("Check {}", probe(17))),
                task: format!("Report on {}", probe(18)),
                harness: Some(Harness::Codex),
                model: Some(model.clone()),
                permission_mode: Some(PermissionMode::FullAccess),
            })),
        })
        .delegation(ScriptDelegation::Branch {
            bind: SCRIPT.into(),
            outcome: ScriptDelegationMatch::Success,
            matched: Vec::new(),
            otherwise: Vec::new(),
        })
        .on_wake(Script::new());
    EngineConfig::default()
        .script_delay_factor(0.)
        .delegation_script(Harness::Codex, &model, Script::new())
        .script(SCRIPT, script)
}

fn config(script: Script) -> EngineConfig {
    EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, script)
}

fn has_agent(view: &crate::view::WorkspaceView) -> bool {
    view.active_tab()
        .is_some_and(|tab| tab.copy.borrow().native.get(AGENT).is_some())
}

fn has_call(view: &crate::view::WorkspaceView) -> bool {
    view.active_tab()
        .is_some_and(|tab| !tab.copy.borrow().items().is_empty())
}

fn has_launch(view: &crate::view::WorkspaceView) -> bool {
    view.active_tab().is_some_and(|tab| {
        let Some(DecisionId::Permission(id)) = tab.decisions.order().first() else {
            return false;
        };
        tab.permission_review(id)
            .is_some_and(|review| review.details.launch.is_some())
    })
}

fn control_question() -> avcode_events::QuestionRequest {
    avcode_events::QuestionRequest {
        title: Some("Prepared control".into()),
        questions: vec![avcode_events::Question {
            key: "control".into(),
            text: "Keep the turn waiting?".into(),
            options: vec![avcode_events::QuestionOption {
                label: "Yes".into(),
                description: None,
            }],
            required: true,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn prepared(
    config: EngineConfig,
    folder: &str,
    ask: bool,
    ready: fn(&crate::view::WorkspaceView) -> bool,
) -> Result<Fixture> {
    let mut fixture = Fixture::with_config(config, size(px(1080.), px(900.)), ThemeMode::Light)?;
    let folder = std::path::PathBuf::from(folder);
    fixture.update(|view, _, cx| view.start_prepared(SCRIPT, None, Some(folder), cx))?;
    fixture.wait("the prepared thread", |view| {
        view.active_tab()
            .is_some_and(crate::thread_tab::ThreadTab::ready)
    })?;
    fixture.prompt("Check the prepared request.")?;
    if ask {
        fixture.wait("the prepared request", |view| {
            ready(view)
                && view.active_tab().is_some_and(|tab| {
                    matches!(
                        tab.decisions.order().first(),
                        Some(DecisionId::Permission(_))
                    )
                })
        })?;
        fixture.permission_ready()?;
    } else {
        fixture.wait("the prepared control question", |view| {
            view.active_tab().is_some_and(|tab| {
                matches!(tab.decisions.order().first(), Some(DecisionId::Question(_)))
            })
        })?;
        fixture.frame()?;
    }
    Ok(fixture)
}

/// What one surface shaped and drew of the probes: its lines as first
/// drawn, then the review opened in full and scrolled to its end.
fn surface_seen(fixture: &mut Fixture) -> Result<Seen> {
    use crate::composer::{permission_card, reviewed_value};
    let mut drawn = Vec::new();
    let frame = |fixture: &mut Fixture, drawn: &mut Vec<String>| -> Result<()> {
        reviewed_value::record();
        permission_card::record_permission_text();
        fixture.window(|window, _| window.refresh())?;
        fixture.frame()?;
        drawn.extend(reviewed_value::take().into_iter().map(|(text, ..)| text));
        drawn.push(permission_card::take_permission_text().0);
        drawn.push(permission_card::take_permission_input_text());
        Ok(())
    };
    frame(fixture, &mut drawn)?;
    if fixture.window(|window, _| window.try_find("permission-expand-target").is_some())? {
        fixture.click("permission-expand-target")?;
        fixture.frame()?;
        frame(fixture, &mut drawn)?;
    }
    if fixture.window(|window, _| window.try_find("permission-review-scrollbox").is_some())? {
        fixture.window(|window, cx| {
            window.scroll(
                "permission-review-scrollbox",
                ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                cx,
            );
        })?;
        frame(fixture, &mut drawn)?;
    }
    let spelled = (0..=LAST - FIRST)
        .map(probe)
        .filter(|&character| {
            let marker = format!("⟨U+{:04X}⟩", u32::from(character));
            drawn.iter().any(|text| text.contains(&marker))
        })
        .collect();
    let shaped = SHAPED
        .lock()
        .map(|shaped| shaped.clone())
        .unwrap_or_default();
    let observed = fixture.window(|window, _| {
        base::test_support::texts(window)
            .into_iter()
            .filter(|text| missing(text.text()) && in_card(text.path()))
            .map(|text| text.text().to_string())
            .collect::<Vec<_>>()
    })?;
    Ok(Seen {
        shaped,
        observed,
        spelled,
        drawn,
    })
}

/// Whether an element path runs through a permission card: the Deck's or a
/// native timeline's (`permission-decision`) or a Needs you card.
fn in_card(path: &[ElementId]) -> bool {
    path.iter().any(|id| match id {
        ElementId::Name(name) => {
            name.as_ref() == "permission-decision" || name.starts_with("attention-card-")
        }
        _ => false,
    })
}

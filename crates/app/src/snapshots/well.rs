//! The Recessed Well's scenes and checks. A cohort is fed through the
//! app's own event path (the engine's limits allow six delegations a
//! cohort; the well must hold any number the events carry), with the
//! child threads' summaries, so the sidebar's tree shows the same cohort.

use std::path::Path;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    DelegationId, DelegationLink, DelegationOutcome, DelegationRequest, DelegationResult,
    DelegationSelection, DelegationState, EngineEvent, Harness, Seq, StopReason, ThreadActivity,
    ThreadEvent, ThreadId, ThreadSummary, ToolCallId, TurnId,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{Pixels, Size, px, size};

use super::{Fixture, Result, thread_setup::timeline};

mod checks;
mod cost;
mod marks;
mod parity;
mod scrollbars;
mod sources;

pub(super) use checks::check;

const SCRIPT: &str = "recessed-well";
const CLOCK: u64 = 1_800_000_000_000;
const GALLERY: &str = "recessed-well";
const SCENES: &[&str] = &[
    "well-demo",
    "well-mixed",
    "well-mixed-shelf",
    "well-one",
    "well-worst",
    "well-many",
    "well-folded",
    "well-narrow",
];

/// The state a scene gives one delegated thread.
#[derive(Clone, Copy)]
enum Kind {
    Done,
    Working,
    Waiting,
    Failed,
    /// Cancelled from its parent thread; its summary says so and is unread.
    Cancelled,
    /// Stopped at a length limit: the parent records a failure, the
    /// child's summary the limit.
    Limited,
    /// The harness declined to continue: a failure to the parent, a
    /// refusal in the child's summary.
    Declined,
}

struct Agent {
    title: &'static str,
    harness: Harness,
    kind: Kind,
    /// Seconds since the cohort started.
    elapsed: u64,
    /// Seconds after the cohort started that its thread was made.
    born: u64,
}

const fn agent(title: &'static str, harness: Harness, kind: Kind, elapsed: u64) -> Agent {
    Agent {
        title,
        harness,
        kind,
        elapsed,
        born: 0,
    }
}

/// A cohort whose sources disagree unless every surface reads the same
/// one: threads made in another order than requested (and than their
/// activity), made later than requested, a cancellation only the parent
/// knows, and a blank title.
fn mixed() -> Vec<Agent> {
    let born = |agent: Agent, born| Agent { born, ..agent };
    vec![
        born(
            agent("Review storage recovery", Harness::Codex, Kind::Done, 48),
            30,
        ),
        born(
            agent(
                "Verify replay order",
                Harness::Antigravity,
                Kind::Working,
                132,
            ),
            10,
        ),
        born(agent("   ", Harness::ClaudeCode, Kind::Cancelled, 40), 20),
        born(
            agent("Measure the sidebar list", Harness::Codex, Kind::Failed, 21),
            0,
        ),
        born(
            agent("Summarise the long log", Harness::Codex, Kind::Limited, 55),
            40,
        ),
        born(
            agent(
                "Draft the risky migration",
                Harness::ClaudeCode,
                Kind::Declined,
                62,
            ),
            50,
        ),
    ]
}

fn demo() -> Vec<Agent> {
    vec![
        agent("Review storage recovery", Harness::Codex, Kind::Done, 48),
        agent(
            "Verify replay order",
            Harness::Antigravity,
            Kind::Working,
            132,
        ),
        agent(
            "Check the recorded-session tests",
            Harness::ClaudeCode,
            Kind::Waiting,
            75,
        ),
        agent("Measure the sidebar list", Harness::Codex, Kind::Failed, 21),
    ]
}

fn worst() -> Vec<Agent> {
    vec![
        agent(
            "Refactor anodized dark theme tokens — Đặng Thị Ngọc Hân & Aleksandra Wiśniewska-Kowalczyk",
            Harness::Codex,
            Kind::Waiting,
            6_120,
        ),
        agent(
            "Donaudampfschifffahrtsgesellschaftskapitänswitwenrentenversicherungsbeitragsrückerstattung",
            Harness::ClaudeCode,
            Kind::Working,
            95,
        ),
        agent("J", Harness::Antigravity, Kind::Done, 3),
        agent("   \n\t  ", Harness::Codex, Kind::Working, 12),
        agent(
            "مراجعة ترتيب إعادة التشغيل بعد انقطاع",
            Harness::ClaudeCode,
            Kind::Failed,
            40,
        ),
        agent(
            "<script>alert(1)</script> **bold** &amp;",
            Harness::Antigravity,
            Kind::Done,
            8,
        ),
    ]
}

fn many(count: usize) -> Vec<Agent> {
    let kinds = [
        Kind::Done,
        Kind::Working,
        Kind::Done,
        Kind::Waiting,
        Kind::Done,
        Kind::Failed,
    ];
    let harnesses = [Harness::Codex, Harness::ClaudeCode, Harness::Antigravity];
    (0..count)
        .map(|index| {
            agent(
                TITLES[index % TITLES.len()],
                harnesses[index % harnesses.len()],
                kinds[index % kinds.len()],
                7 + index as u64 * 13,
            )
        })
        .collect()
}

const TITLES: [&str; 6] = [
    "Review storage recovery",
    "Verify replay order",
    "Check the recorded-session tests",
    "Measure the sidebar list",
    "Read the permission review",
    "Compare the saved sequences",
];

pub(super) fn captures(
    requested: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    dimensions_label: &str,
) -> Result<bool> {
    if requested != GALLERY && !SCENES.contains(&requested) {
        return Ok(false);
    }
    for &scene in SCENES
        .iter()
        .filter(|&&scene| requested == GALLERY || requested == scene)
    {
        for &(label, mode) in modes {
            // The narrow scene is drawn at the smallest window; its name
            // says the size it was drawn at.
            let (size, drawn) = if scene == "well-narrow" {
                let height = f32::from(dimensions.height);
                (size(px(670.), dimensions.height), format!("670x{height}"))
            } else {
                (dimensions, dimensions_label.to_owned())
            };
            let mut fixture = prepare(scene, size, mode)?;
            let file = output.join(format!("{scene}-{label}-{drawn}.png"));
            fixture.save(&file)?;
            log::info!("saved {}", file.display());
        }
    }
    Ok(true)
}

fn prepare(scene: &str, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let agents = match scene {
        "well-one" => demo().into_iter().take(1).collect(),
        "well-worst" => worst(),
        "well-mixed" | "well-mixed-shelf" => mixed(),
        "well-many" => many(18),
        _ => demo(),
    };
    let mut fixture = cohort(&agents, dimensions, mode)?;
    if scene.starts_with("well-mixed") {
        // One child is being stopped: the well, the sidebar and the shelf
        // all say so.
        marks::stop_child(&mut fixture)?;
    }
    if scene == "well-mixed-shelf" {
        fixture.click("thread-agents")?;
        fixture.frame()?;
    }
    if scene == "well-folded" {
        let key = first_item(&mut fixture)?;
        fixture.click(("recessed-well-head", key))?;
        fixture.frame()?;
    }
    Ok(fixture)
}

/// A parent thread whose turn started `agents`, settled as each says.
fn cohort(agents: &[Agent], dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let config = EngineConfig::default()
        .script_delay_factor(0.)
        .script(SCRIPT, Script::new());
    let mut fixture = Fixture::with_config(config, dimensions, mode)?;
    let parent = fixture.start(SCRIPT, None)?;
    fixture.wait("the parent thread", |view| {
        view.active_tab().is_some_and(|tab| tab.ready())
    })?;
    fixture.update(|view, _, cx| view.set_snapshot_clock(|| CLOCK, cx))?;
    let turn = fixture
        .read(|view| {
            view.active_tab()
                .map(|tab| TurnId(tab.copy.borrow().last_seq().map_or(Seq::FIRST, Seq::next)))
        })
        .ok_or("no parent thread")?;
    let start = CLOCK - agents.iter().map(|agent| agent.elapsed).max().unwrap_or(0) * 1_000;
    let mut opening = vec![
        ThreadEvent::UserMessage {
            text: "Check storage, replay and the tests in parallel.".into(),
        },
        ThreadEvent::MessageChunk {
            text: "I’ll hand each check to its own delegated thread.".into(),
        },
    ];
    for (index, agent) in agents.iter().enumerate() {
        opening.extend(requested(index, agent, turn));
    }
    timeline::apply_at(&mut fixture, opening, start)?;
    for (index, agent) in agents.iter().enumerate() {
        if let Some(settled) = settled(index, agent) {
            let at = start + agent.elapsed * 1_000;
            timeline::apply_at(&mut fixture, vec![settled], at)?;
        }
    }
    timeline::apply_at(&mut fixture, vec![end()], CLOCK)?;
    let summaries = agents
        .iter()
        .enumerate()
        .map(|(index, agent)| EngineEvent::ThreadSummaryChanged {
            summary: child_summary(index, agent, &parent, start),
        })
        .collect();
    fixture.update(|view, window, cx| view.apply_batch(summaries, window, cx))?;
    fixture.frame()?;
    fixture.frame()?;
    Ok(fixture)
}

fn child_id(index: usize) -> ThreadId {
    ThreadId::new(format!("well-child-{index}"))
}

fn requested(index: usize, agent: &Agent, turn: TurnId) -> [ThreadEvent; 3] {
    let id = DelegationId(format!("well-{index}"));
    [
        ThreadEvent::DelegationRequested(DelegationRequest {
            id: id.clone(),
            turn,
            cohort: turn,
            client_request_id: format!("well-{index}"),
            tool_call: ToolCallId::new(format!("well-{index}")),
            title: agent.title.into(),
            selection: DelegationSelection {
                harness: agent.harness,
                model: String::new(),
            },
            ..Default::default()
        }),
        ThreadEvent::DelegatedThreadLinked(DelegationLink {
            delegation: id.clone(),
            child: child_id(index),
            turn,
            effective_mode: Default::default(),
        }),
        ThreadEvent::DelegationChanged {
            delegation: id,
            state: DelegationState::Running,
        },
    ]
}

fn settled(index: usize, agent: &Agent) -> Option<ThreadEvent> {
    let outcome = match agent.kind {
        Kind::Done => DelegationOutcome::Completed,
        Kind::Failed | Kind::Limited | Kind::Declined => DelegationOutcome::Failed,
        Kind::Cancelled => DelegationOutcome::Cancelled,
        Kind::Working | Kind::Waiting => return None,
    };
    Some(ThreadEvent::DelegationChanged {
        delegation: DelegationId(format!("well-{index}")),
        state: DelegationState::Settled {
            result: DelegationResult {
                outcome,
                ..Default::default()
            },
        },
    })
}

fn child_summary(index: usize, agent: &Agent, parent: &ThreadId, start: u64) -> ThreadSummary {
    let mut summary = ThreadSummary::new(
        avcode_events::ThreadInfo {
            id: child_id(index),
            parent: Some(parent.clone()),
            driver: avcode_events::DriverSpec::Scripted {
                script: SCRIPT.into(),
            },
        },
        agent.title.into(),
        start + agent.born * 1_000,
    );
    summary.delegated_harness = Some(agent.harness);
    summary.turn_started_at_ms = Some(start);
    summary.updated_at_ms = start + agent.elapsed * 1_000;
    summary.activity = match agent.kind {
        Kind::Working => ThreadActivity::Running,
        Kind::Waiting => ThreadActivity::WaitingForPermission,
        Kind::Done | Kind::Limited | Kind::Declined => ThreadActivity::Idle,
        // A cancelled turn ends as an interruption in the child's summary.
        Kind::Cancelled => ThreadActivity::Interrupted,
        // A delegated thread that failed says so in its own summary.
        Kind::Failed => ThreadActivity::Failed,
    };
    // How its last turn ended, as the storage projection keeps it.
    let ending = |reason, origin| avcode_events::TurnEnding { reason, origin };
    summary.last_turn_end = match agent.kind {
        Kind::Working | Kind::Waiting => None,
        Kind::Done => Some(ending(StopReason::Completed, None)),
        Kind::Failed => Some(ending(StopReason::Failed, None)),
        Kind::Cancelled => Some(ending(
            StopReason::Cancelled,
            Some(avcode_events::StopOrigin::CancelledDelegation),
        )),
        Kind::Limited => Some(ending(StopReason::MaxTokens, None)),
        Kind::Declined => Some(ending(StopReason::Refusal, None)),
    };
    summary.unread = matches!(agent.kind, Kind::Cancelled);
    summary
}

fn end() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Completed,
        detail: None,
    }
}

/// A parent thread with a cohort of `count` for the measured workloads,
/// and its well's key.
pub(in crate::snapshots) fn measured(count: usize, mode: ThemeMode) -> Result<(Fixture, usize)> {
    let mut fixture = cohort(&many(count), size(px(1080.), px(760.)), mode)?;
    let key = first_item(&mut fixture)?;
    Ok((fixture, key))
}

/// The conversation item of the cohort's first delegation: the well's key.
fn first_item(fixture: &mut Fixture) -> Result<usize> {
    fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            copy.delegations
                .ordered()
                .find_map(|(_, record)| record.item)
        })
        .ok_or_else(|| "no delegation in the scene".into())
}

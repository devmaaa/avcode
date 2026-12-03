//! The worst-case gallery: the prepared worst-case demos (the Demos list's
//! "Worst case" entries) played through the engine as the person would
//! start them, with the sidebar's threads, the harness catalogues and
//! discovery fed as the engine reports them. One scene per dataset and
//! state, so each can be drawn without a window and compared with the
//! ordinary demo's pictures.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use avcode_engine::EngineConfig;
use avcode_events::{DriverSpec, ThreadId};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, ScrollDelta, Size, point, px};

use super::dock::press;
use super::dock::review_scroll::{choice_id, read_to_allow};
use super::{Fixture, Result};
use crate::composer::deck::Card;
use crate::thread::questions::DecisionId;

mod catalogues;
mod sidebar;

const GALLERY: &str = "break-ui";

/// Which prepared worst-case demo a scene plays.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Data {
    Worst,
    Empty,
    One,
    Maximum,
    Failed,
}

/// What the scene shows once the demo has played.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// The Decision Deck untucked over a long draft.
    Deck,
    /// The deck tucked into its bar over the draft.
    Tucked,
    /// Every permission refused, the question in front.
    Question,
    /// The harness shelf on the open thread's harness.
    Shelf,
    /// The permission mode shelf over the waiting requests.
    Mode,
    /// Tool requests refused until a launch with a short assignment is the
    /// front card.
    Launch(Variant),
    /// Launches allowed: the Agents shelf open.
    Agents,
    /// Launches allowed: the first delegated thread open, its crumb.
    Child,
    /// Launches allowed: the parent scrolled to its Recessed Well.
    Well,
    /// The New Thread screen's Demos list filtered to the worst cases.
    Demos,
    /// Every folder of the sidebar folded, so their names stand together.
    Folders,
}

/// Which launch card a launch scene shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Variant {
    Plain,
    Opened,
}

const SCENES: &[(&str, Data, State)] = &[
    ("break-worst-deck", Data::Worst, State::Deck),
    ("break-worst-tucked", Data::Worst, State::Tucked),
    ("break-worst-question", Data::Worst, State::Question),
    ("break-worst-shelf", Data::Worst, State::Shelf),
    ("break-worst-mode", Data::Worst, State::Mode),
    (
        "break-worst-launch",
        Data::Worst,
        State::Launch(Variant::Plain),
    ),
    (
        "break-worst-launch-open",
        Data::Worst,
        State::Launch(Variant::Opened),
    ),
    ("break-worst-agents", Data::Worst, State::Agents),
    ("break-worst-child", Data::Worst, State::Child),
    ("break-worst-well", Data::Worst, State::Well),
    ("break-worst-demos", Data::Worst, State::Demos),
    ("break-empty-deck", Data::Empty, State::Deck),
    ("break-empty-shelf", Data::Empty, State::Shelf),
    ("break-one-deck", Data::One, State::Deck),
    ("break-one-question", Data::One, State::Question),
    ("break-one-shelf", Data::One, State::Shelf),
    ("break-one-agents", Data::One, State::Agents),
    ("break-one-child", Data::One, State::Child),
    ("break-max-deck", Data::Maximum, State::Deck),
    ("break-one-launch", Data::One, State::Launch(Variant::Plain)),
    ("break-max-tucked", Data::Maximum, State::Tucked),
    ("break-max-question", Data::Maximum, State::Question),
    ("break-max-shelf", Data::Maximum, State::Shelf),
    ("break-max-agents", Data::Maximum, State::Agents),
    ("break-max-well", Data::Maximum, State::Well),
    ("break-max-folders", Data::Maximum, State::Folders),
    ("break-failed-deck", Data::Failed, State::Deck),
];

/// The person's first message: its first line becomes the thread's title,
/// cut by the engine at 80 characters.
const PROMPT: &str = "Aleksandra Wiśniewska-Kowalczyk asked why the dark seams look brighter on 1x displays than on Retina — check the tokens, the well and the deck, and hand the slow parts to agents.";

/// A long draft as a person pastes it: names, a URL, three scripts.
pub(super) const DRAFT: &str = "Also verify the dark etched seam contrast on 1x and 2x Retina for Aleksandra Wiśniewska-Kowalczyk and Đặng Thị Ngọc Hân, see https://example.com/workspaces/northwind-industries-holdings/projects/q3-launch/docs/9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f?tab=comments&filter=unresolved and keep Benachrichtigungseinstellungen, مراجعة ترتيب إعادة التشغيل and 王秀英 intact. Then re-run the measure at 1,284 threads and compare with the baseline from last week before anything is merged, and tell me which of the six agents touched crates/app/src/theme/tokens.rs.";

impl Data {
    fn script(self) -> &'static str {
        match self {
            Self::Worst => "worst-case",
            Self::Empty => "worst-case-empty",
            Self::One => "worst-case-one",
            Self::Maximum => "worst-case-maximum",
            Self::Failed => "worst-case-failed",
        }
    }

    fn prompt(self) -> &'static str {
        match self {
            Self::One => "k",
            Self::Empty => "?",
            _ => PROMPT,
        }
    }

    /// The requests that wait at once when the demo pauses.
    fn waiting(self) -> usize {
        match self {
            Self::Worst => 6,
            Self::One => 1,
            Self::Maximum => 32,
            Self::Empty | Self::Failed => 0,
        }
    }
}

pub(super) fn captures(
    requested: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    dimensions_label: &str,
) -> Result<bool> {
    if requested != GALLERY && !SCENES.iter().any(|(name, ..)| *name == requested) {
        return Ok(false);
    }
    for &(name, data, state) in SCENES
        .iter()
        .filter(|(name, ..)| requested == GALLERY || requested == *name)
    {
        for &(label, mode) in modes {
            let file = output.join(format!("{name}-{label}-{dimensions_label}.png"));
            match prepare(data, state, dimensions, mode) {
                Ok(mut fixture) => {
                    fixture.save(&file)?;
                    log::info!("saved {}", file.display());
                }
                // A scene the data cannot reach is part of the report.
                Err(error) => log::error!("{name} {label}: {error}"),
            }
        }
    }
    Ok(true)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| {
            u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
        })
}

pub(super) fn prepared_scene(
    name: &str,
    dimensions: Size<Pixels>,
    mode: ThemeMode,
) -> Result<Fixture> {
    let (_, data, state) = SCENES
        .iter()
        .find(|(scene, _, _)| *scene == name)
        .ok_or_else(|| format!("unknown worst-case scene {name}"))?;
    prepare(*data, *state, dimensions, mode).map_err(|error| format!("{name}: {error}").into())
}

pub(super) fn scene_names() -> impl Iterator<Item = &'static str> {
    SCENES.iter().map(|(name, _, _)| *name)
}

fn prepare(data: Data, state: State, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let config = EngineConfig::default().script_delay_factor(0.0);
    let mut fixture = Fixture::workspace(config, dimensions, mode, true)?;
    fixture.wait(
        "initial thread listing",
        crate::view::WorkspaceView::sidebar_idle,
    )?;
    let parent = fixture.start(data.script(), None)?;
    fixture.prompt(data.prompt())?;
    let waiting = data.waiting();
    if waiting == 0 {
        fixture.wait("the turn to end", super::scenes::ended)?;
    } else {
        fixture.wait("the waiting requests", |view| {
            view.active_tab()
                .is_some_and(|tab| tab.copy.borrow().pending_count() >= waiting)
        })?;
    }
    sidebar::apply(data, &mut fixture, now())?;
    catalogues::apply(data, &mut fixture)?;
    fixture.permission_ready()?;
    act(state, data, &parent, &mut fixture)?;
    fixture.permission_ready()?;
    Ok(fixture)
}

fn act(state: State, data: Data, parent: &ThreadId, fixture: &mut Fixture) -> Result<()> {
    match state {
        State::Deck | State::Tucked => {
            if data.waiting() > 0 {
                match data {
                    Data::Worst => focus_request(fixture, "worst-heredoc", false)?,
                    Data::One => focus_request(fixture, "one", false)?,
                    Data::Maximum => focus_request(fixture, "max-0", true)?,
                    _ => {}
                }
                fixture.click("deck-tuck")?;
            }
            fixture.window(|window, cx| window.input(DRAFT, cx))?;
            fixture.frame()?;
            if state == State::Deck && data.waiting() > 0 {
                fixture.click("deck-tucked")?;
            }
            Ok(())
        }
        State::Question => {
            // Refuse every request from the keyboard, as a person clears
            // the deck, until the question comes forward.
            for _ in 0..(data.waiting() + 8) {
                if pending(fixture) == 0 {
                    break;
                }
                // A request with no refusal can only be allowed.
                finish_tool_request(fixture)?;
            }
            fixture.wait("the question", |view| {
                view.active_tab().is_some_and(|tab| {
                    let copy = tab.copy.borrow();
                    copy.pending_decision_count() > copy.pending_count()
                })
            })
        }
        State::Shelf => {
            fixture.update(|view, window, cx| {
                view.set_snapshot_driver(DriverSpec::Claude, window, cx);
            })?;
            fixture.click("thread-model")
        }
        State::Mode => fixture.click("thread-permission-mode"),
        State::Agents | State::Child => {
            launch(fixture)?;
            if state == State::Agents {
                fixture.click("thread-agents")
            } else {
                let child = first_child(fixture).ok_or("no delegated thread")?;
                fixture.open(&child)
            }
        }
        State::Well => show_well(data, parent, fixture),
        State::Launch(variant) => {
            let name = match (data, variant) {
                (Data::One, _) => "one",
                (Data::Maximum, _) => "max-0",
                (_, Variant::Opened) => "worst-0",
                _ => "worst-1",
            };
            focus_request(fixture, name, true)?;
            match variant {
                // The first launch carries the 16 KiB brief, opened in full.
                Variant::Opened => {
                    fixture.click("delegation-assignment-preview")?;
                    fixture.permission_ready()
                }
                Variant::Plain => Ok(()),
            }
        }
        State::Folders => {
            focus_request(fixture, "max-0", true)?;
            let folders = sidebar::folders(data);
            fixture.update(|view, window, cx| {
                for folder in folders {
                    view.set_snapshot_pref(
                        crate::preferences::Change::ToggleFolder(Some(folder)),
                        window,
                        cx,
                    );
                }
            })
        }
        State::Demos => {
            press(fixture, &["cmd-n"])?;
            fixture.click("new-thread-harness")?;
            fixture.frame()?;
            fixture.click("harness-tab-Demos")?;
            fixture.frame()?;
            fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
            press(fixture, &["w", "o", "r", "s", "t"])
        }
    }
}

fn show_well(data: Data, parent: &ThreadId, fixture: &mut Fixture) -> Result<()> {
    let (first_launch, review) = if data == Data::Maximum {
        ("max-0", "max-0")
    } else {
        ("worst-1", "worst-heredoc")
    };
    focus_request(fixture, first_launch, true)?;
    let allow = choice_id(fixture, avcode_events::PermissionOptionKind::AllowOnce)
        .ok_or("the well fixture has no launch approval")?;
    read_to_allow(fixture, &allow)?;
    fixture.click(allow)?;
    wait_for_child(fixture)?;
    focus_request(fixture, review, false)?;
    let item = well_item(fixture).ok_or("no well")?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(parent, item, true, cx))
}

fn focus_request(fixture: &mut Fixture, name: &str, launch: bool) -> Result<()> {
    let find = |view: &crate::view::WorkspaceView| {
        let copy = view.active_tab()?.copy.borrow();
        copy.pending_decisions().into_iter().find(|decision| {
            let DecisionId::Permission(id) = decision else {
                return false;
            };
            let Some(call) = copy.permission_tool(id) else {
                return false;
            };
            if launch {
                copy.delegations
                    .for_tool(&call.id)
                    .and_then(|record| record.request.as_ref())
                    .is_some_and(|request| request.client_request_id == name)
            } else {
                call.id.0 == name && call.kind != avcode_events::ToolKind::Delegate
            }
        })
    };
    fixture.wait(&format!("request {name}"), |view| find(view).is_some())?;
    let card = Card::Decision(fixture.read(find).ok_or("the named decision disappeared")?);
    fixture.update(|view, window, cx| view.promote_card(&card, window, cx))?;
    fixture.permission_ready()?;
    if fixture.read(|view| view.snapshot_deck_front()) != (Some(card), false) {
        return Err(format!("the prepared scene did not show request {name}").into());
    }
    Ok(())
}

fn pending(fixture: &mut Fixture) -> usize {
    fixture.read(|view| {
        view.active_tab()
            .map_or(0, |tab| tab.copy.borrow().pending_count())
    })
}

/// Whether the front request asks to start a delegated thread: its grant
/// names the delegation tool.
fn front_is_launch(fixture: &mut Fixture) -> bool {
    fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            let copy = tab.copy.borrow();
            let Some(Card::Decision(DecisionId::Permission(id))) = view.snapshot_deck_front().0
            else {
                return false;
            };
            matches!(
                copy.pending_permission(&id),
                Some(crate::thread::Item::Permission { grant: Some(grant), .. })
                    if grant.contains("delegate")
            )
        })
    })
}

/// Press each key in turn until one answers the front request.
fn answer(fixture: &mut Fixture, keys: &[&str]) -> Result<bool> {
    for key in keys {
        let before = pending(fixture);
        press(fixture, &[key])?;
        fixture.permission_ready()?;
        if pending(fixture) < before {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Clear the deck from the keyboard as a person would: allow launches in
/// the thread from the first launch whose card lets it (one whose
/// assignment is too long for its card waits for its full review), and
/// refuse each tool request, or allow one that offers no refusal.
fn launch(fixture: &mut Fixture) -> Result<()> {
    for _ in 0..64 {
        if pending(fixture) == 0 || first_child(fixture).is_some() {
            break;
        }
        let answered = if front_is_launch(fixture) {
            read_assignment(fixture)?;
            answer(fixture, &["cmd-2", "cmd-1", "cmd-3"])?
        } else {
            finish_tool_request(fixture)?
        };
        if !answered {
            return Err("no key answered the front request".into());
        }
    }
    wait_for_child(fixture)
}

fn read_assignment(fixture: &mut Fixture) -> Result<()> {
    if fixture.click("delegation-assignment-preview").is_ok() {
        fixture.frame()?;
        fixture.window(|window, cx| {
            window.scroll(
                "permission-review-scrollbox",
                ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
                cx,
            );
        })?;
        fixture.permission_ready()?;
    }
    Ok(())
}

fn wait_for_child(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("a delegated thread", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.copy
                .borrow()
                .delegations
                .ordered()
                .any(|(_, card)| card.link.is_some())
        })
    })?;
    fixture.permission_ready()
}

fn finish_tool_request(fixture: &mut Fixture) -> Result<bool> {
    if answer(fixture, &["cmd-3", "cmd-1"])? {
        return Ok(true);
    }
    if fixture.click("permission-expand-target").is_err() {
        return Ok(false);
    }
    fixture.frame()?;
    fixture.window(|window, cx| {
        window.scroll(
            "permission-review-scrollbox",
            ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
            cx,
        );
    })?;
    fixture.permission_ready()?;
    answer(fixture, &["cmd-1"])
}

fn first_child(fixture: &mut Fixture) -> Option<ThreadId> {
    fixture.read(|view| {
        let tab = view.active_tab()?;
        let copy = tab.copy.borrow();
        copy.delegations
            .ordered()
            .find_map(|(_, card)| card.link.as_ref().map(|link| link.child.clone()))
    })
}

fn well_item(fixture: &mut Fixture) -> Option<usize> {
    fixture.read(|view| {
        let tab = view.active_tab()?;
        let copy = tab.copy.borrow();
        copy.delegations.ordered().find_map(|(_, card)| card.item)
    })
}

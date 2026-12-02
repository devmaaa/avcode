use avcode_engine::EngineConfig;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListOffset, Pixels, Size, px};

use super::{
    Fixture, Result, charts, conversation_controls, diffs, prototype, shell, storage, syntax,
    thread_setup,
};
use crate::thread::Item;
use crate::view::WorkspaceView;

#[derive(Clone, Copy)]
pub(super) struct Scene {
    pub(super) name: &'static str,
    pub(super) script: &'static str,
    stage: Stage,
}

#[derive(Clone, Copy)]
enum Stage {
    Done,
    Row(usize),
    MarkdownTable,
    LargeMessage,
    Syntax,
    Disclose(usize),
    Diff(usize),
    RunningTool,
    Pending,
    Allow,
    AllowThread,
    Reject,
    Stop,
    Stopping,
    Streaming,
    Detached,
    Draft,
    Find,
    MultiplePermissions,
    History(usize),
    Empty,
    SavedTree,
    SaveFailed,
    Interrupted,
    ThreadSetup(thread_setup::Scene),
    Shell(shell::Scene),
    Dock(super::dock::Scene),
    Prototype(prototype::Scene),
    Chart(charts::Stage),
}

const SCENES: &[Scene] = &[
    Scene::new("empty", "", Stage::Empty),
    Scene::new("saved-threads", "", Stage::SavedTree),
    Scene::new("save-failed", "", Stage::SaveFailed),
    Scene::new("interrupted-turn", "", Stage::Interrupted),
    Scene::new("markdown-tour", "markdown-tour", Stage::Done),
    Scene::new("markdown-opening", "markdown-tour", Stage::Disclose(1)),
    Scene::new("markdown-table", "markdown-tour", Stage::MarkdownTable),
    Scene::new("large-message", "markdown-tour", Stage::LargeMessage),
    Scene::new("tool-calls", "tool-calls", Stage::Row(0)),
    Scene::new("tool-running", "tool-calls", Stage::RunningTool),
    Scene::new("tool-read", "tool-calls", Stage::Disclose(2)),
    Scene::new("tool-diff", "tool-calls", Stage::Diff(4)),
    Scene::new("tool-terminal", "tool-calls", Stage::Disclose(10)),
    Scene::new("permission-pending", "permission", Stage::Pending),
    Scene::new(
        "permission-multiple",
        "permission",
        Stage::MultiplePermissions,
    ),
    Scene::new("permission-allowed", "permission", Stage::Allow),
    Scene::new(
        "permission-allowed-thread",
        "permission",
        Stage::AllowThread,
    ),
    Scene::new("permission-rejected", "permission", Stage::Reject),
    Scene::new(
        "permission-deck",
        "permission",
        Stage::Dock(super::dock::Scene::Deck),
    ),
    Scene::new(
        "permission-deck-tucked",
        "permission",
        Stage::Dock(super::dock::Scene::DeckTucked),
    ),
    Scene::new(
        "permission-deck-shelf",
        "permission",
        Stage::Dock(super::dock::Scene::DeckShelf),
    ),
    Scene::new(
        "harness-shelf",
        "markdown-tour",
        Stage::Dock(super::dock::Scene::HarnessShelf),
    ),
    Scene::new(
        "harness-shelf-demos",
        "markdown-tour",
        Stage::Dock(super::dock::Scene::NewThreadDemos),
    ),
    Scene::new("failed-turn", "failed-turn", Stage::Done),
    Scene::new("cancelled-turn", "cancelled-turn", Stage::Stop),
    Scene::new("burst", "burst", Stage::Done),
    Scene::new("burst-live", "burst", Stage::Streaming),
    Scene::new("stopping-turn", "cancelled-turn", Stage::Stopping),
    Scene::new("new-reply", "burst", Stage::Detached),
    Scene::new("composer-draft", "markdown-tour", Stage::Draft),
    Scene::new("thread-search", "long-thread", Stage::Find),
    Scene::new("long-thread", "long-thread", Stage::History(1_000)),
    Scene::new("long-thread-scrolled", "long-thread", Stage::History(500)),
];

pub(super) fn named(name: &str) -> Result<Vec<Scene>> {
    let setup = thread_setup::SCENES
        .iter()
        .map(|&(name, stage)| Scene::new(name, "", Stage::ThreadSetup(stage)));
    if name == "thread-setup" {
        return Ok(setup.collect());
    }
    let shell = shell::SCENES
        .iter()
        .map(|&(name, stage)| Scene::new(name, "", Stage::Shell(stage)));
    if name == "shell" {
        return Ok(SCENES
            .iter()
            .copied()
            .filter(|scene| {
                matches!(
                    scene.stage,
                    Stage::Empty
                        | Stage::SavedTree
                        | Stage::SaveFailed
                        | Stage::Interrupted
                        | Stage::History(_)
                )
            })
            .chain(setup)
            .chain(shell)
            .collect());
    }
    if name == "conversation" {
        let syntax = syntax::SCENES
            .iter()
            .map(|&(scene, _)| Scene::new(scene, scene, Stage::Syntax));
        return Ok(SCENES
            .iter()
            .copied()
            .filter(|scene| !matches!(scene.stage, Stage::Empty | Stage::SavedTree))
            .chain(setup.filter(|scene| scene.name == "permission-mode-log"))
            .chain(syntax)
            .collect());
    }
    let prototype = prototype::SCENES
        .iter()
        .map(|&(name, stage)| Scene::new(name, "", Stage::Prototype(stage)));
    if name == "prototype" {
        return Ok(prototype.collect());
    }
    let scenes = SCENES
        .iter()
        .copied()
        .chain(setup)
        .chain(shell)
        .chain(prototype)
        .chain(
            syntax::SCENES
                .iter()
                .map(|&(scene, _)| Scene::new(scene, scene, Stage::Syntax)),
        );
    let diff_scenes = diffs::SCENES
        .iter()
        .map(|&scene| Scene::new(scene, scene, Stage::Diff(1)));
    if name == "diffs" {
        return Ok(SCENES
            .iter()
            .copied()
            .filter(|scene| matches!(scene.stage, Stage::Diff(_)))
            .chain(diff_scenes)
            .collect());
    }
    let chart_scenes = charts::SCENES
        .iter()
        .map(|&(name, script, stage)| Scene::new(name, script, Stage::Chart(stage)));
    if name == "charts" {
        return Ok(chart_scenes.collect());
    }
    let scenes = scenes.chain(diff_scenes).chain(chart_scenes);
    if name == "all" {
        return Ok(scenes.collect());
    }
    scenes
        .clone()
        .find(|scene| scene.name == name)
        .map(|scene| vec![scene])
        .ok_or_else(|| {
            let names = scenes
                .map(|scene| scene.name)
                .collect::<Vec<_>>()
                .join(", ");
            format!("unknown scene {name:?}. Choose all or one of {names}").into()
        })
}

impl Scene {
    const fn new(name: &'static str, script: &'static str, stage: Stage) -> Self {
        Self {
            name,
            script,
            stage,
        }
    }

    fn speed(&self) -> f64 {
        if matches!(
            self.stage,
            Stage::Stop | Stage::Stopping | Stage::Streaming | Stage::Detached | Stage::RunningTool
        ) {
            1.0
        } else {
            0.0
        }
    }

    pub(super) fn fixture(self, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
        let config = EngineConfig::default();
        match self.stage {
            Stage::ThreadSetup(stage) => stage.fixture(dimensions, mode),
            Stage::Prototype(stage) => stage.fixture(dimensions, mode),
            Stage::Chart(stage) => charts::fixture(self.script, stage, dimensions, mode),
            Stage::Empty | Stage::SavedTree => {
                Fixture::with_config(storage::scripts(config), dimensions, mode)
            }
            Stage::Shell(_) => Fixture::with_config(
                storage::scripts(config.script_delay_factor(0.0)),
                dimensions,
                mode,
            ),
            Stage::SaveFailed | Stage::Interrupted => Fixture::with_config(
                storage::failed_store(storage::scripts(config)),
                dimensions,
                mode,
            ),
            _ => {
                if let Some(config) =
                    syntax::config(self.script).or_else(|| diffs::config(self.script))
                {
                    let mut fixture = Fixture::with_config(config, dimensions, mode)?;
                    fixture.start(self.script, None)?;
                    Ok(fixture)
                } else {
                    Fixture::new(self.script, self.speed(), dimensions, mode)
                }
            }
        }
    }

    pub(super) fn play(self, fixture: &mut Fixture) -> Result<()> {
        match self.stage {
            Stage::ThreadSetup(stage) => return stage.play(fixture),
            Stage::Shell(stage) => return stage.play(fixture),
            Stage::Prototype(stage) => return stage.play(fixture),
            Stage::Dock(stage) => return super::dock::play(stage, fixture),
            Stage::Chart(stage) => return charts::play(self.script, stage, fixture),
            Stage::Empty => {
                return fixture.wait("empty thread list", |view| {
                    view.thread_rows().is_some_and(<[_]>::is_empty)
                });
            }
            Stage::SavedTree => return storage::tree(fixture),
            Stage::SaveFailed => return storage::failed(fixture, false),
            Stage::Interrupted => return storage::failed(fixture, true),
            Stage::Find => {
                history(fixture)?;
                return conversation_controls::find(fixture);
            }
            Stage::Draft => return conversation_controls::draft(fixture),
            Stage::LargeMessage => return super::large_messages::scene(fixture),
            Stage::MultiplePermissions => {
                conversation_controls::multiple(fixture)?;
                // Pictures show a request after its settling time.
                return fixture.permission_ready();
            }
            _ => {}
        }
        if let Stage::History(row) = self.stage {
            history(fixture)?;
            return if row == 1_000 {
                Ok(())
            } else {
                scroll_history_to(fixture, row / 2 + 1).map(|_| ())
            };
        }
        if self.script == "diff-large" {
            return diffs::play_large(fixture);
        }
        fixture.prompt(prompt(self.script))?;
        match self.stage {
            Stage::Pending | Stage::Allow | Stage::AllowThread | Stage::Reject => self.permission(fixture),
            Stage::Stop | Stage::Stopping => {
                fixture.wait("first group of streamed cases", |view| {
                    answer_len(view) >= 140
                })?;
                if matches!(self.stage, Stage::Stopping) {
                    return conversation_controls::stopping(fixture);
                }
                fixture.window(|window, cx| window.press("cmd-.", cx))?;
                fixture.wait("cancelled turn", |view| {
                    ended(view) && has_end(view, avcode_events::StopReason::Cancelled)
                })
            }
            Stage::RunningTool => fixture.wait("in-progress tool call", |view| {
                view.active_tab().is_some_and(|tab| tab.copy.borrow().items().iter().any(|item| {
                    matches!(item, Item::Tool(call) if call.status == avcode_events::ToolStatus::InProgress)
                }))
            }),
            Stage::Detached => conversation_controls::detached(fixture),
            Stage::Streaming => fixture.wait("partial streamed answer", |view| {
                answer_len(view) >= 2_500 && !ended(view)
            }),
            _ => self.after_settled(fixture),
        }
    }

    fn after_settled(self, fixture: &mut Fixture) -> Result<()> {
        fixture.wait("turn to finish", |view| ended(view) && answer_len(view) > 0)?;
        match self.stage {
            Stage::Row(row) => scroll_to(fixture, row),
            Stage::MarkdownTable => table(fixture),
            Stage::Syntax
                if fixture.window(|window, _| {
                    window.viewport_size().width < crate::theme::PANEL_BREAKPOINT
                })? =>
            {
                scroll_to(fixture, 1)
            }
            Stage::Disclose(row) => {
                focus_item(fixture, row)?;
                fixture.frame()?;
                Ok(())
            }
            Stage::Diff(item) => {
                focus_item(fixture, item)?;
                diffs::wait_ready(fixture)
            }
            _ => Ok(()),
        }
    }

    fn permission(self, fixture: &mut Fixture) -> Result<()> {
        fixture.wait("permission request", |view| {
            view.active_tab().is_some_and(|tab| {
                tab.copy
                    .borrow()
                    .items()
                    .iter()
                    .any(|item| matches!(item, Item::Permission { outcome: None, .. }))
            })
        })?;
        let choice = match self.stage {
            Stage::Allow => "permission-allow",
            Stage::AllowThread => "permission-always",
            Stage::Reject => "permission-reject",
            // Pictures show a request after its settling time.
            _ => return fixture.permission_ready(),
        };
        fixture.permission_ready()?;
        fixture.click(choice)?;
        fixture.wait("permission branch to finish", |view| {
            ended(view)
                && view.active_tab().is_some_and(|tab| {
                    tab.copy.borrow().items().iter().any(|item| {
                        matches!(
                            item,
                            Item::Permission {
                                outcome: Some(_),
                                ..
                            }
                        )
                    })
                })
        })
    }
}

fn prompt(script: &str) -> &'static str {
    match script {
        "markdown-tour" => "Walk me through how a message reaches the engine and comes back.",
        "tool-calls" => "Check the replay fixtures and update the sequence assertion.",
        "diff-endings" | "diff-regions" | "diff-empty" | "diff-large" => {
            "Review the changes to the replay fixtures."
        }
        "permission" => "Write a short report with the replay findings.",
        "failed-turn" => "Read the fixture and check its expected result.",
        "cancelled-turn" => "Check all of the recorded test cases.",
        "syntax-systems" => "Show the sequence check in a few languages.",
        "syntax-web" => "Show how to present the latest sequence on the web.",
        "syntax-formats" => "Show the fixture in common file formats.",
        "syntax-liquid" => "Show a Liquid template for the thread title.",
        _ => "Show me how the replay checks work.",
    }
}

pub(super) fn ended(view: &WorkspaceView) -> bool {
    view.active_tab().is_some_and(|tab| {
        !tab.copy.borrow().turn_running() && !tab.copy.borrow().items().is_empty()
    })
}

fn has_end(view: &WorkspaceView, reason: avcode_events::StopReason) -> bool {
    view.active_tab().is_some_and(|tab| matches!(
        tab.copy.borrow().items().last(), Some(Item::TurnEnd { reason: last, .. }) if *last == reason
    ))
}

pub(super) fn answer_len(view: &WorkspaceView) -> usize {
    view.active_tab().map_or(0, |tab| {
        tab.copy
            .borrow()
            .items()
            .iter()
            .rev()
            .find_map(|item| {
                if let Item::Message { text } = item {
                    Some(text.len())
                } else {
                    None
                }
            })
            .unwrap_or_default()
    })
}

pub(super) fn history(fixture: &mut Fixture) -> Result<()> {
    fixture.wait("the last of the 500 prepared turns", |view| {
        view.active_tab().is_some_and(|tab| {
            let thread = tab.copy.borrow();
            !thread.turn_running()
                && thread.timeline.prompts().last().is_some_and(|&index| {
                    matches!(&thread.items()[index], Item::User { text }
                        if text.contains("500"))
                })
        })
    })
}

/// Goes to a prepared numbered turn through the same bounded page requests
/// as the conversation. Returns the mounted item and the row test keys.
pub(super) fn scroll_history_to(
    fixture: &mut Fixture,
    turn: usize,
) -> Result<(usize, usize, usize)> {
    for _ in 0..128 {
        let (id, location, older) = fixture
            .read(|view| {
                let tab = view.active_tab()?;
                let shown = tab.conversation_copy();
                let thread = shown.borrow();
                let mut prompts = thread.timeline.prompts().iter().filter_map(|&index| {
                    let Item::User { text } = &thread.items()[index] else {
                        return None;
                    };
                    Some((text.split("**").nth(1)?.parse::<usize>().ok()?, index))
                });
                let (first, index) = prompts.next()?;
                let index = if first == turn {
                    Some(index)
                } else {
                    prompts.find_map(|(number, item)| (number == turn).then_some(item))
                };
                let location = index.and_then(|index| {
                    Some((
                        index,
                        thread.item_seq(index)?.0 as usize,
                        thread.item_seq(index + 1)?.0 as usize,
                    ))
                });
                Some((tab.info.id.clone(), location, first > turn))
            })
            .ok_or("no prepared prompts in the history window")?;
        if let Some(location) = location {
            scroll_to(fixture, location.0)?;
            return Ok(location);
        }
        fixture.update(|view, _, cx| {
            if older {
                view.load_older_near_top(&id, cx);
            } else {
                view.load_newer_near_bottom(&id, cx);
            }
        })?;
        fixture.wait("the adjacent history page", |view| {
            view.active_tab().is_some_and(|tab| !tab.history.waiting())
        })?;
    }
    Err("the prepared history turn was never mounted".into())
}

pub(super) fn scroll_to(fixture: &mut Fixture, row: usize) -> Result<()> {
    let (state, row) = fixture
        .read(|view| {
            view.active_tab().map(|tab| {
                let shown = tab.conversation_copy();
                let thread = shown.borrow();
                (
                    tab.list.clone(),
                    thread
                        .timeline
                        .row(row)
                        .unwrap_or(thread.timeline.rows().len()),
                )
            })
        })
        .ok_or("no thread")?;
    state.scroll_to(ListOffset {
        item_ix: row,
        offset_in_item: px(0.),
    });
    fixture.frame()?;
    Ok(())
}

fn focus_item(fixture: &mut Fixture, item: usize) -> Result<()> {
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no thread")?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(&id, item, true, cx))
}

fn table(fixture: &mut Fixture) -> Result<()> {
    scroll_to(fixture, 4)?;
    if fixture.window(|window, _| window.viewport_size().width < crate::theme::PANEL_BREAKPOINT)? {
        let list = fixture
            .read(|view| view.active_tab().map(|tab| tab.list.clone()))
            .ok_or("no thread")?;
        list.scroll_by(px(320.));
        fixture.frame()?;
    }
    Ok(())
}

//! Off-screen thread setup and permission scenes. The engine always uses demo configuration.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use avcode_engine::{EngineConfig, LogError, LogStore, Script, ThreadLog};
use avcode_events::{
    DiscoveryFailure, DiscoveryResult, DriverSpec, EngineEvent, Harness, HarnessDiscovery,
    Installation, LoginState, PermissionMode, ProbeFailure, RejectionKind, ThreadEvent,
    ThreadSummary, VersionState,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::{Pixels, Size};

use super::{Fixture, Result};
use crate::new_thread::{Edit, StartState};

mod first_draft;
mod keyboard;
pub(super) mod timeline;

pub(super) use first_draft::first_draft;
pub(super) use keyboard::keyboard;
use keyboard::keys;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scene {
    Disabled,
    Checking,
    Installed,
    Unavailable,
    Empty,
    DiscoveryFailed,
    FolderFailed,
    Rejected,
    Closed,
    Open,
    Narrowed,
    Waiting,
    Log,
}

pub(super) const SCENES: &[(&str, Scene)] = &[
    ("new-thread-disabled", Scene::Disabled),
    ("new-thread-checking", Scene::Checking),
    ("new-thread-installed", Scene::Installed),
    ("new-thread-unavailable", Scene::Unavailable),
    ("new-thread-empty", Scene::Empty),
    ("new-thread-discovery-failed", Scene::DiscoveryFailed),
    ("new-thread-folder-error", Scene::FolderFailed),
    ("new-thread-rejected", Scene::Rejected),
    ("permission-mode-closed", Scene::Closed),
    ("permission-mode-open", Scene::Open),
    ("permission-mode-narrowed", Scene::Narrowed),
    ("permission-mode-waiting", Scene::Waiting),
    ("permission-mode-log", Scene::Log),
];

impl Scene {
    pub(super) fn fixture(self, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
        match self {
            Self::Open | Self::Log => Fixture::new("markdown-tour", 0., dimensions, mode),
            Self::Narrowed => {
                let config = EngineConfig::default().script(
                    "narrowed-demo",
                    Script::new()
                        .report_permission_mode(Duration::ZERO, PermissionMode::FullAccess),
                );
                let mut fixture = Fixture::with_config(config, dimensions, mode)?;
                fixture.start("narrowed-demo", None)?;
                Ok(fixture)
            }
            Self::Waiting => waiting_fixture(dimensions, mode),
            Self::Rejected => Fixture::with_config(
                EngineConfig::default().log_store(Arc::new(UnwritableLog)),
                dimensions,
                mode,
            ),
            _ => Fixture::workspace(
                EngineConfig::default(),
                dimensions,
                mode,
                self == Self::Checking,
            ),
        }
    }

    pub(super) fn play(self, fixture: &mut Fixture) -> Result<()> {
        match self {
            Self::Open | Self::Narrowed | Self::Waiting | Self::Log => {
                return self.active_thread(fixture);
            }
            _ => {}
        }
        fixture.frame()?;
        fixture.click("new-thread")?;
        fixture.frame()?;
        match self {
            Self::Installed | Self::Unavailable | Self::FolderFailed => self.discovered(fixture),
            Self::Empty => send_discovery(fixture, Vec::new()),
            Self::DiscoveryFailed => send_result(
                fixture,
                DiscoveryResult::Failed {
                    reason: DiscoveryFailure::WorkerStopped,
                    harnesses: vec![],
                },
            ),
            Self::Closed => {
                fixture.update(|view, _, cx| {
                    view.change_draft(Edit::Mode(PermissionMode::FullAccess), cx);
                })?;
                type_draft(fixture, "Review the permission choices.")?;
                fixture.wait("Full access to take effect", |view| {
                    view.active_tab().is_some_and(|tab| {
                        tab.copy.borrow().mode().effective == PermissionMode::FullAccess
                    })
                })
            }
            Self::Rejected => {
                type_draft(fixture, "Review the project notes.")?;
                fixture.wait("the start rejection", |view| {
                    view.new_thread_draft().is_some_and(|draft| {
                        let expected = crate::rejection::notice(RejectionKind::Storage, crate::rejection::Scope::Start);
                        matches!(&draft.state, StartState::Rejected(message) if Some(message.as_str()) == expected)
                    })
                })?;
                let retained = fixture.cx.update(|cx| {
                    fixture.view.read(cx).snapshot_draft_value(cx).as_ref()
                        == "Review the project notes."
                });
                if !retained {
                    return Err("a rejected start cleared the draft".into());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn discovered(self, fixture: &mut Fixture) -> Result<()> {
        let harnesses = if self == Self::Unavailable {
            unavailable()
        } else {
            installed()
        };
        send_discovery(fixture, harnesses)?;
        fixture.frame()?;
        // Harnesses are chosen on the harness shelf behind the composer.
        fixture.click("new-thread-harness")?;
        fixture.click("harness-tab-Claude")?;
        if self != Self::Unavailable {
            fixture.click("Claude Code")?;
            let folder = if self == Self::Installed {
                std::env::home_dir()
                    .unwrap_or_else(|| PathBuf::from("/Users/demo"))
                    .join("Projects/field-notes")
            } else {
                PathBuf::from("relative-folder")
            };
            fixture.update(|view, _, cx| {
                view.change_draft(Edit::Folder(Some(folder)), cx);
            })?;
        }
        Ok(())
    }

    fn active_thread(self, fixture: &mut Fixture) -> Result<()> {
        match self {
            Self::Open => {
                fixture.frame()?;
                fixture.click("thread-permission-mode")?;
                keys(fixture, &["down", "down"])
            }
            Self::Narrowed => {
                fixture.prompt("Review permissions for this project.")?;
                fixture.wait("the harness’s mode request to be limited", |view| {
                    view.active_tab().is_some_and(|tab| {
                        let mode = tab.copy.borrow().mode();
                        mode.requested == PermissionMode::FullAccess
                            && mode.effective == PermissionMode::Ask
                    })
                })
            }
            Self::Waiting => show_waiting_mode(fixture),
            Self::Log => {
                timeline::apply(fixture, timeline::events())?;
                sidebar(fixture)
            }
            _ => Ok(()),
        }
    }
}

fn type_draft(fixture: &mut Fixture, text: &str) -> Result<()> {
    fixture.click("new-thread")?;
    fixture.prompt(text)
}

fn waiting_fixture(dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let script = Script::new()
        .emit(
            Duration::ZERO,
            ThreadEvent::MessageChunk {
                text: "I’ll check the notes while this turn is running.".into(),
            },
        )
        .emit(
            Duration::from_secs(30),
            ThreadEvent::MessageChunk {
                text: "Done.".into(),
            },
        );
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script("waiting-demo", script),
        dimensions,
        mode,
    )?;
    fixture.start("waiting-demo", None)?;
    Ok(fixture)
}

fn show_waiting_mode(fixture: &mut Fixture) -> Result<()> {
    fixture.prompt("Check the notes for this project.")?;
    fixture.wait("the scripted turn to be running", |view| {
        view.active_tab().is_some_and(|tab| tab.running())
    })?;
    fixture.click("thread-permission-mode")?;
    keys(fixture, &["up", "enter"])?;
    let waiting = |view: &crate::view::WorkspaceView| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().waiting_mode() == Some(PermissionMode::FullAccess))
    };
    fixture.wait("the waiting mode to be logged", waiting)?;
    let id = fixture
        .update(|view, _, _| {
            let id = view.active_tab().map(|tab| tab.info.id.clone());
            view.unload_active_thread();
            id
        })?
        .ok_or("the waiting mode needs an open thread")?;
    fixture.open(&id)?;
    fixture.wait("the waiting mode to replay", waiting)
}

fn send_discovery(fixture: &mut Fixture, harnesses: Vec<HarnessDiscovery>) -> Result<()> {
    send_result(
        fixture,
        DiscoveryResult::Completed {
            harnesses,
            warning: None,
        },
    )
}

fn send_result(fixture: &mut Fixture, result: DiscoveryResult) -> Result<()> {
    fixture.update(|view, window, cx| {
        view.apply_batch(vec![EngineEvent::DiscoveryFinished { result }], window, cx);
    })?;
    fixture.frame().map(|_| ())
}

#[derive(Debug)]
struct UnwritableLog;

impl LogStore for UnwritableLog {
    fn open(
        &self,
        _: &avcode_events::ThreadId,
    ) -> std::result::Result<Box<dyn ThreadLog>, LogError> {
        Err(LogError::new("Local storage is full."))
    }
}

fn installed() -> Vec<HarnessDiscovery> {
    vec![
        found(
            Harness::ClaudeCode,
            LoginState::SignedIn {
                kind: Default::default(),
            },
            "2.1.0",
        ),
        found(Harness::Codex, LoginState::NotSignedIn, "1.2.0"),
        found(
            Harness::Antigravity,
            LoginState::CouldNotTell {
                reason: ProbeFailure::UnsupportedProtocolVersion { version: 2 },
            },
            "0.9.0",
        ),
    ]
}

fn unavailable() -> Vec<HarnessDiscovery> {
    vec![
        HarnessDiscovery {
            harness: Harness::ClaudeCode,
            installations: Vec::new(),
            without_installation: avcode_events::Readiness::NotInstalled,
            ..HarnessDiscovery::default()
        },
        found(
            Harness::Codex,
            LoginState::CouldNotTell {
                reason: ProbeFailure::TimedOut,
            },
            "1.2.0",
        ),
        found(Harness::Antigravity, LoginState::NotSignedIn, "1.0.0"),
    ]
}

fn found(harness: Harness, login: LoginState, version: &str) -> HarnessDiscovery {
    let executable = PathBuf::from("/usr/local/bin/example-harness");
    HarnessDiscovery {
        harness,
        installations: vec![Installation {
            real_path: executable.clone(),
            executable,
            version: VersionState::Known {
                version: version.into(),
            },
            login,
            readiness: prepared_readiness(login),
        }],
        ..HarnessDiscovery::default()
    }
}

fn sidebar(fixture: &mut Fixture) -> Result<()> {
    fixture.wait(
        "the engine’s sidebar list to settle",
        crate::view::WorkspaceView::sidebar_idle,
    )?;
    fixture.update(|view, window, cx| {
        let Some(thread) = view
            .thread_rows()
            .and_then(|rows| rows.first())
            .map(|row| row.summary.as_ref().clone())
        else {
            return Err("demo thread missing from the sidebar".into());
        };
        let updated = thread.updated_at_ms;
        let mut threads = vec![thread];
        for (id, title, driver, folder, minutes_ago) in [
            (
                "review",
                "Review permissions",
                DriverSpec::Claude,
                "/Projects/field-notes",
                3,
            ),
            (
                "checks",
                "Run project checks",
                DriverSpec::Codex,
                "/Projects/field-notes-with-a-long-name",
                12,
            ),
            (
                "notes",
                "Summarize changes",
                DriverSpec::Antigravity,
                "/Projects/workspace",
                40,
            ),
        ] {
            let parent = threads.last().map(|thread| thread.info.id.clone());
            let info = avcode_events::ThreadInfo {
                id: avcode_events::ThreadId::new(id),
                parent,
                driver,
            };
            let mut summary = ThreadSummary::new(
                info,
                title.into(),
                updated.saturating_sub(minutes_ago * 60_000),
            );
            summary.working_directory = Some(folder.into());
            threads.push(summary);
        }
        view.apply_batch(
            threads
                .into_iter()
                .map(|summary| EngineEvent::ThreadSummaryChanged { summary })
                .collect(),
            window,
            cx,
        );
        Ok(())
    })?
}

pub(super) fn prepared_readiness(login: LoginState) -> avcode_events::Readiness {
    use avcode_events::Readiness;
    match login {
        LoginState::SignedIn { .. } => Readiness::Ready,
        LoginState::NotSignedIn => Readiness::SignedOut,
        LoginState::CouldNotTell {
            reason: ProbeFailure::UnsupportedProtocolVersion { .. },
        } => Readiness::UpdateNeeded {
            reason: "The ACP protocol version is unsupported.".into(),
        },
        LoginState::CouldNotTell { reason } => Readiness::CouldNotCheck {
            reason: reason.to_string(),
        },
        LoginState::Unknown => Readiness::Unknown,
    }
}

pub(super) fn first_discovery() -> Result<()> {
    use gpui_kit::test::TestWindowExt as _;

    let folder = "/Projects/first-run";
    let text = "Keep my first message.";
    for explicit in [false, true] {
        let mut fixture = Scene::Checking.fixture(
            gpui_kit::size(crate::theme::MIN_WIDTH, crate::theme::MIN_HEIGHT),
            ThemeMode::Light,
        )?;
        fixture.update(|view, window, cx| view.snapshot_open_folder(folder, false, window, cx))?;
        fixture.window(|window, cx| window.input(text, cx))?;
        let demo = DriverSpec::Scripted {
            script: "markdown-tour".into(),
        };
        if explicit {
            fixture.update(|view, _, cx| view.change_draft(Edit::Driver(demo.clone()), cx))?;
        }
        send_discovery(
            &mut fixture,
            vec![found(
                Harness::Codex,
                LoginState::SignedIn {
                    kind: Default::default(),
                },
                "0.171.0",
            )],
        )?;
        let expected = if explicit { demo } else { DriverSpec::Codex };
        if !fixture.read(|view| {
            view.new_thread_draft()
                .and_then(|draft| draft.driver.as_ref())
                == Some(&expected)
                && view.snapshot_new_thread_saved() == text
                && view.snapshot_discovery_draft_folder() == Some(std::path::Path::new(folder))
        }) || fixture.update(|view, _, cx| view.snapshot_draft_value(cx))? != text
        {
            return Err(
                "first discovery did not preserve the New Thread draft and explicit harness choice"
                    .into(),
            );
        }
        let request = fixture.read(crate::view::WorkspaceView::snapshot_discovery_last_request);
        fixture.cx.advance_clock(Duration::from_secs(120));
        fixture.frame()?;
        if fixture.read(crate::view::WorkspaceView::snapshot_discovery_last_request) != request {
            return Err("idle New Thread scheduled a discovery check".into());
        }
    }
    log::info!(
        "First discovery adopted the ready harness and kept explicit choices and draft text"
    );
    log::info!(
        "Idle New Thread made zero discovery requests over two minutes of the off-screen clock"
    );
    Ok(())
}

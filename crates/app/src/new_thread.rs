//! The new thread draft and its start command.

use std::path::{Path, PathBuf};

use avcode_events::{Command, DriverSpec, PermissionMode, RequestId, ThreadId};

use crate::composer::submission::Stop;
use crate::discovery::Discovery;

#[derive(Default)]
pub(crate) struct NewThread {
    pub(crate) draft: Option<Draft>,
    pub(crate) folder: Option<PathBuf>,
}

pub(crate) struct Draft {
    pub(crate) parent: Option<ThreadId>,
    pub(crate) driver: Option<DriverSpec>,
    pub(crate) mode: PermissionMode,
    pub(crate) state: StartState,
    pub(crate) stop_notice: Option<String>,
}

#[derive(Default)]
pub(crate) enum StartState {
    #[default]
    Editing,
    ChoosingFolder,
    Starting {
        request: RequestId,
        prompt: Option<String>,
        stop: Stop,
    },
    FolderFailed(String),
    Rejected(String),
}

pub(crate) enum Edit {
    Open(Option<ThreadId>, PermissionMode),
    Defaults(Option<PathBuf>, DriverSpec),
    Retarget(Option<PathBuf>, DriverSpec),
    Close,
    Driver(DriverSpec),
    Mode(PermissionMode),
    ChooseFolder,
    Folder(Option<PathBuf>),
    Submitted(RequestId, Option<String>),
    Disconnected,
    StartStopRejected(String),
    FolderFailed(String),
    Rejected(String),
}

impl NewThread {
    pub(crate) fn apply(&mut self, event: Edit) {
        match event {
            Edit::Open(parent, limit) => {
                self.draft = Some(Draft {
                    parent,
                    driver: None,
                    mode: PermissionMode::Ask.min(limit),
                    state: StartState::Editing,
                    stop_notice: None,
                });
            }
            Edit::Close => self.draft = None,
            _ => self.apply_to_draft(event),
        }
    }

    fn apply_to_draft(&mut self, event: Edit) {
        let Some(draft) = &mut self.draft else { return };
        if !matches!(event, Edit::StartStopRejected(_)) {
            draft.stop_notice = None;
        }
        draft.state = match event {
            Edit::Driver(driver) => {
                draft.driver = Some(driver);
                StartState::Editing
            }
            Edit::Defaults(folder, driver) => {
                self.folder = folder;
                draft.driver = Some(driver);
                StartState::Editing
            }
            Edit::Retarget(folder, driver) => {
                draft.parent = None;
                draft.mode = PermissionMode::Ask;
                draft.driver = Some(driver);
                self.folder = folder;
                StartState::Editing
            }
            Edit::Mode(mode) => {
                draft.mode = mode;
                StartState::Editing
            }
            Edit::ChooseFolder => StartState::ChoosingFolder,
            Edit::Folder(folder) => {
                if let Some(folder) = folder {
                    if folder.to_str().is_none() || !folder.is_absolute() {
                        return draft.state = StartState::FolderFailed(
                            "That folder couldn’t be used. Choose another working folder.".into(),
                        );
                    }
                    self.folder = Some(folder);
                }
                StartState::Editing
            }
            Edit::Submitted(request, prompt) => StartState::Starting {
                request,
                prompt,
                stop: Stop::default(),
            },
            Edit::StartStopRejected(notice) => {
                draft.stop_notice = Some(notice);
                return;
            }
            Edit::Disconnected => StartState::Editing,
            Edit::FolderFailed(reason) => StartState::FolderFailed(reason),
            Edit::Rejected(reason) => StartState::Rejected(reason),
            _ => return,
        };
    }

    pub(crate) fn pending(&self) -> Option<RequestId> {
        match self.draft.as_ref()?.state {
            StartState::Starting { request, .. } => Some(request),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn can_start(&self, discovery: &Discovery) -> bool {
        self.selection(discovery).is_some()
    }

    pub(crate) fn opening_stop(&mut self) -> Option<&mut Stop> {
        match &mut self.draft.as_mut()?.state {
            StartState::Starting { stop, .. } => Some(stop),
            _ => None,
        }
    }

    pub(crate) fn stop(&mut self, request: RequestId) -> Option<Command> {
        let start = self.pending()?;
        let draft = self.draft.as_mut()?;
        let StartState::Starting {
            prompt: Some(_),
            stop,
            ..
        } = &mut draft.state
        else {
            return None;
        };
        if !stop.begin(request) {
            return None;
        }
        draft.stop_notice = None;
        Some(Command::CancelStartThread { start, request })
    }

    pub(crate) fn take_start(&mut self, request: RequestId) -> Option<(Option<String>, Stop)> {
        if self.pending() != Some(request) {
            return None;
        }
        match std::mem::take(&mut self.draft.as_mut()?.state) {
            StartState::Starting { prompt, stop, .. } => Some((prompt, stop)),
            _ => None,
        }
    }

    pub(crate) fn start(
        &self,
        request: RequestId,
        limit: PermissionMode,
        discovery: &Discovery,
        initial_prompt: Option<String>,
    ) -> Option<Command> {
        let (draft, driver, working_directory) = self.selection(discovery)?;
        Some(Command::StartThread {
            request,
            driver: driver.clone(),
            parent: draft.parent.clone(),
            working_directory: working_directory.map(str::to_owned),
            permission_mode: draft.mode.min(limit),
            initial_prompt,
        })
    }

    fn selection(&self, discovery: &Discovery) -> Option<(&Draft, &DriverSpec, Option<&str>)> {
        let draft = self.draft.as_ref().filter(|draft| !draft.busy())?;
        let driver = draft.driver.as_ref()?;
        let working_directory = if matches!(driver, DriverSpec::Scripted { .. }) {
            self.folder.as_deref().and_then(Path::to_str)
        } else {
            let available = discovery
                .choices()
                .any(|choice| choice.driver == *driver && choice.status.ready());
            let folder = self.folder.as_ref().and_then(|folder| folder.to_str());
            Some(folder.filter(|_| available)?)
        };
        Some((draft, driver, working_directory))
    }
}

impl Draft {
    pub(crate) fn busy(&self) -> bool {
        matches!(
            self.state,
            StartState::Starting { .. } | StartState::ChoosingFolder
        )
    }

    pub(crate) fn needs_folder(&self) -> bool {
        matches!(
            self.driver,
            Some(DriverSpec::Claude | DriverSpec::Codex | DriverSpec::Antigravity)
        )
    }
}

pub(crate) fn folder_label(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(relative) if relative.as_os_str().is_empty() => "~".into(),
        Some(relative) => format!("~/{}", relative.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_opening_stop_names_the_start_and_survives_thread_started() {
        for accepted_first in [false, true] {
            let mut setup = NewThread::default();
            let start = RequestId(1);
            let stop = RequestId(2);
            setup.apply(Edit::Open(None, PermissionMode::FullAccess));
            setup.apply(Edit::Submitted(start, Some("First draft".into())));
            assert_eq!(
                setup.stop(stop),
                Some(Command::CancelStartThread {
                    start,
                    request: stop
                })
            );
            assert!(setup.stop(RequestId(3)).is_none());
            assert!(setup.take_start(RequestId(3)).is_none());
            if accepted_first {
                assert!(setup.opening_stop().is_some_and(|state| state.accept(stop)));
            }
            let (prompt, mut state) = setup.take_start(start).unwrap();
            assert_eq!(prompt.as_deref(), Some("First draft"));
            assert!(state.active());
            assert_eq!(state.accept(stop), !accepted_first);
            state.end();
            assert!(!state.active());
        }
    }

    #[test]
    fn starting_a_demo_keeps_its_working_folder_and_respects_the_parent_limit() {
        let mut setup = NewThread::default();
        let parent = ThreadId::new("parent");
        setup.apply(Edit::Open(Some(parent.clone()), PermissionMode::ReadOnly));
        assert_eq!(
            setup.draft.as_ref().map(|draft| draft.mode),
            Some(PermissionMode::ReadOnly)
        );
        setup.apply(Edit::Folder(Some("/tmp/project".into())));
        setup.apply(Edit::Driver(DriverSpec::Scripted {
            script: "permission".into(),
        }));
        assert!(
            matches!(setup.start(RequestId(1), PermissionMode::ReadOnly, &Discovery::Disabled, None),
                Some(Command::StartThread { parent: Some(id), working_directory: Some(folder), permission_mode: PermissionMode::ReadOnly, .. })
                if id == parent && folder == "/tmp/project"
            )
        );
        setup.apply(Edit::Close);
        assert_eq!(setup.folder.as_deref(), Some(Path::new("/tmp/project")));
    }

    #[test]
    fn starting_a_child_applies_the_current_limit_to_a_wider_draft() {
        let mut setup = NewThread::default();
        setup.apply(Edit::Open(
            Some(ThreadId::new("parent")),
            PermissionMode::FullAccess,
        ));
        setup.apply(Edit::Driver(DriverSpec::Scripted {
            script: "permission".into(),
        }));
        setup.apply(Edit::Mode(PermissionMode::FullAccess));
        assert!(matches!(
            setup.start(
                RequestId(1),
                PermissionMode::ReadOnly,
                &Discovery::Disabled,
                None
            ),
            Some(Command::StartThread {
                permission_mode: PermissionMode::ReadOnly,
                ..
            })
        ));
    }

    #[test]
    fn an_invalid_folder_is_reported_as_a_folder_problem() {
        let mut setup = NewThread::default();
        setup.apply(Edit::Open(None, PermissionMode::FullAccess));
        setup.apply(Edit::ChooseFolder);
        setup.apply(Edit::Folder(Some("relative".into())));
        let draft = setup.draft.as_ref().unwrap();
        assert!(!draft.busy());
        assert!(matches!(
            &draft.state,
            StartState::FolderFailed(reason) if reason == "That folder couldn’t be used. Choose another working folder."
        ));
        assert!(setup.folder.is_none());
    }

    #[test]
    fn a_real_harness_requires_a_folder_and_a_current_signed_in_installation() {
        use avcode_events::{
            DiscoveryResult, Harness, HarnessDiscovery, Installation, LoginState, VersionState,
        };

        let mut setup = NewThread::default();
        setup.apply(Edit::Open(None, PermissionMode::FullAccess));
        setup.apply(Edit::Driver(DriverSpec::Claude));
        let mut discovery = Discovery::Finished(DiscoveryResult::Completed {
            harnesses: vec![HarnessDiscovery {
                harness: Harness::ClaudeCode,
                installations: vec![Installation {
                    executable: "/usr/local/bin/example-harness".into(),
                    real_path: "/usr/local/bin/example-harness".into(),
                    login: LoginState::SignedIn {
                        kind: Default::default(),
                    },
                    version: VersionState::Known {
                        version: "1.0.0".into(),
                    },
                }],
            }],
        });

        assert!(!setup.can_start(&discovery));
        setup.apply(Edit::Folder(Some("/tmp/project".into())));
        assert!(
            matches!(setup.start(RequestId(1), PermissionMode::FullAccess, &discovery, Some("First message".into())),
                Some(Command::StartThread {
                    driver: DriverSpec::Claude, working_directory: Some(folder),
                    permission_mode: PermissionMode::Ask, initial_prompt: Some(prompt), ..
                }) if folder == "/tmp/project" && prompt == "First message"
            )
        );
        assert!(discovery.refresh());
        assert!(!setup.can_start(&discovery));
    }

    #[test]
    fn shortens_only_the_actual_home_folder() {
        let home = Some(Path::new("/Users/demo"));
        assert_eq!(folder_label(Path::new("/Users/demo"), home), "~");
        assert_eq!(
            folder_label(Path::new("/Users/demo/src/app"), home),
            "~/src/app"
        );
        assert_eq!(
            folder_label(Path::new("/Users/demonstration"), home),
            "/Users/demonstration"
        );
    }
}

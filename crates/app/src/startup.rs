//! Opens the local store after the window exists and keeps startup retry in that window.

use std::io;
use std::path::{Path, PathBuf};

use avcode_engine::{Engine, EngineEvents, StorageUpgradeNotice};
use avcode_events::HarnessSet;
use gpui_kit::*;

use crate::data;
use crate::theme;
use crate::view::WorkspaceView;

actions!(avcode, [QuitAvcode]);

mod screen;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    AlreadyOpen,
    Locked,
    Damaged,
    DiskFull { additional_bytes: u64 },
    UpgradeCopyConflict,
    Newer,
    Unavailable,
}

impl Failure {
    fn from_io(error: &io::Error) -> Self {
        use avcode_engine::{DatabaseOpenError, DatabaseOpenFailure};

        match error
            .get_ref()
            .and_then(|error| error.downcast_ref::<DatabaseOpenError>())
            .map(|error| error.kind)
        {
            Some(DatabaseOpenFailure::AlreadyRunning) => Self::AlreadyOpen,
            Some(DatabaseOpenFailure::Locked) => Self::Locked,
            Some(DatabaseOpenFailure::NewerSchema { .. }) => Self::Newer,
            Some(DatabaseOpenFailure::Damaged) => Self::Damaged,
            Some(DatabaseOpenFailure::DiskFull { additional_bytes }) => {
                Self::DiskFull { additional_bytes }
            }
            Some(DatabaseOpenFailure::UpgradeCopyConflict) => Self::UpgradeCopyConflict,
            _ if error.kind() == io::ErrorKind::StorageFull => Self::DiskFull {
                additional_bytes: 64 * 1024 * 1024,
            },
            _ => Self::Unavailable,
        }
    }

    fn words(self) -> (&'static str, SharedString) {
        let (title, detail) = match self {
            Self::AlreadyOpen => (
                "avcode is already open with this data",
                "Your threads and drafts are unavailable here. Close the other window, then try again.",
            ),
            Self::Locked => (
                "Another app is using the thread database",
                "Close the app using this database, then try again.",
            ),
            Self::Damaged => (
                "The thread database could be damaged",
                "Keep a copy of the data folder before restoring a backup.",
            ),
            Self::Newer => (
                "Your threads need a newer version of avcode",
                "Open them in the version of avcode that last saved them, or in a newer version.",
            ),
            Self::DiskFull { additional_bytes } => {
                let mib = additional_bytes.div_ceil(1024 * 1024);
                return (
                    "Your threads need more disk space",
                    format!("Free at least {mib} MiB on this disk, then try again.").into(),
                );
            }
            Self::UpgradeCopyConflict => (
                "The copy of your previous thread database needs attention",
                "Keep the existing .before-upgrade file in another folder, then try again.",
            ),
            Self::Unavailable => (
                "Couldn’t open your threads",
                "Check that the data folder is available and you can write to it, then try again.",
            ),
        };
        (title, detail.into())
    }
}

struct Started {
    engine: Engine,
    events: EngineEvents,
    preferences: data::PreferenceFile,
    drafts: crate::composer::drafts::DraftFile,
}

#[cfg(test)]
fn open(directory: &Path, harnesses: HarnessSet) -> Result<Started, Failure> {
    open_with_upgrade_notice(directory, harnesses, None).map_err(|failed| failed.reason)
}

fn open_with_upgrade_notice(
    directory: &Path,
    harnesses: HarnessSet,
    upgrade: Option<StorageUpgradeNotice>,
) -> Result<Started, Failed> {
    let open = || {
        let data = data::local_config(directory, harnesses)?;
        let (mut engine, events) = avcode_engine::start_with_upgrade_notice(data.engine, upgrade)?;
        let lease = engine
            .take_data_folder_lease()
            .ok_or_else(|| io::Error::other("the data folder has no owner lock"))?;
        let drafts = crate::composer::drafts::DraftFile::open(&directory.join("drafts"), lease)?;
        Ok(Started {
            engine,
            events,
            preferences: data.preferences,
            drafts,
        })
    };
    open().map_err(|error| {
        log::error!("could not start the engine: {error}");
        Failed::in_directory(Failure::from_io(&error), directory)
    })
}

enum State {
    Opening(Option<OpeningUpgrade>),
    Failed(Failed),
    Ready(Entity<WorkspaceView>),
}

struct OpeningUpgrade {
    copy: Option<PathBuf>,
}

struct Failed {
    reason: Failure,
    copy: Option<PathBuf>,
}

impl Failed {
    fn in_directory(reason: Failure, directory: &Path) -> Self {
        let copy = match reason {
            Failure::Damaged | Failure::Unavailable | Failure::DiskFull { .. } => {
                avcode_engine::previous_store_copy(&data::database_path(directory))
            }
            _ => None,
        };
        Self { reason, copy }
    }

    fn copy_detail(&self) -> Option<SharedString> {
        self.copy.as_ref().map(|path| {
            format!(
                "A copy of your threads from before the upgrade is kept at {}. Keep it until avcode opens normally.",
                path.display()
            )
            .into()
        })
    }
}

pub(crate) struct StartupView {
    directory: Option<PathBuf>,
    harnesses: HarnessSet,
    state: State,
    attempt: Option<Task<()>>,
    upgrade_notice: Option<Task<()>>,
}

impl StartupView {
    pub(crate) fn mount(harnesses: HarnessSet, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let directory = data::application_directory()
            .inspect_err(|error| log::error!("could not locate application data: {error}"))
            .ok();
        theme::apply_appearance(crate::preferences::Appearance::System, window, cx);
        Self::mount_at(directory, harnesses, window, cx)
    }

    pub(crate) fn mount_at(
        directory: Option<PathBuf>,
        harnesses: HarnessSet,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let view = cx.new(|_| Self::new(directory, harnesses));
        view.update(cx, |view, cx| view.start(window, cx));
        let handle = window.window_handle();
        let menu_view = view.downgrade();
        cx.bind_keys([KeyBinding::new("cmd-q", QuitAvcode, None)]);
        cx.set_menus([Menu::new("avcode").items([MenuItem::action("Quit avcode", QuitAvcode)])]);
        cx.on_action(move |_: &QuitAvcode, cx| {
            let view = menu_view.clone();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let allow_quit = view.update(cx, |view, cx| view.may_quit(window, cx));
                    if allow_quit.unwrap_or(true) {
                        cx.quit();
                    }
                });
            });
        });
        let closing_view = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            closing_view
                .update(cx, |view, cx| view.may_quit(window, cx))
                .unwrap_or(true)
        });
        view
    }

    fn may_quit(&self, window: &mut Window, cx: &mut App) -> bool {
        let State::Ready(view) = &self.state else {
            return true;
        };
        if view.read(cx).allow_quit() {
            view.update(cx, |view, cx| view.quit_after_saving(window, cx));
        } else {
            view.update(cx, |view, cx| view.confirm_quit(window, cx));
        }
        false
    }

    fn new(directory: Option<PathBuf>, harnesses: HarnessSet) -> Self {
        Self {
            directory,
            harnesses,
            state: State::Opening(None),
            attempt: None,
            upgrade_notice: None,
        }
    }

    #[cfg(feature = "snapshots")]
    pub(crate) fn failure_scene(failure: Failure, directory: PathBuf) -> Self {
        let mut view = Self::new(Some(directory), HarnessSet::NONE);
        view.state = State::Failed(Failed {
            reason: failure,
            copy: None,
        });
        view
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attempt.is_some() {
            return;
        }
        self.state = State::Opening(None);
        let directory = self.directory.clone();
        let harnesses = self.harnesses;
        let (notice, upgrading) = StorageUpgradeNotice::channel();
        let opening = cx.background_spawn(async move {
            let directory = directory.ok_or(Failed {
                reason: Failure::Unavailable,
                copy: None,
            })?;
            open_with_upgrade_notice(&directory, harnesses, Some(notice))
        });
        self.upgrade_notice = Some(cx.spawn(async move |this, cx| {
            if let Ok(copy) = upgrading.await {
                let _ = this.update(cx, |view, cx| {
                    if let State::Opening(upgrading) = &mut view.state {
                        *upgrading = Some(OpeningUpgrade { copy });
                        cx.notify();
                    }
                });
            }
        }));
        self.attempt = Some(cx.spawn_in(window, async move |this, cx| {
            let result = opening.await;
            let _ = cx
                .update(|window, cx| this.update(cx, |view, cx| view.finished(result, window, cx)));
        }));
        cx.notify();
    }

    fn finished(
        &mut self,
        result: Result<Started, Failed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attempt = None;
        self.upgrade_notice = None;
        self.state = match result {
            Ok(started) => {
                theme::apply_appearance(started.preferences.value.appearance, window, cx);
                let view = cx.new(|cx| {
                    let mut view = WorkspaceView::new(
                        started.engine,
                        started.events,
                        self.harnesses,
                        started.preferences,
                        window,
                        cx,
                    );
                    view.use_drafts(started.drafts);
                    view
                });
                WorkspaceView::observe_appearance(&view, window);
                State::Ready(view)
            }
            Err(failure) => State::Failed(failure),
        };
        cx.notify();
    }
}

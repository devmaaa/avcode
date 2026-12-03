//! Checks saved working folders off the window thread.
//!
//! Nothing looks at them on a timer. They are looked at when the thread
//! list names a new folder, when the window is focused again, when a turn
//! ends, when the person opens a thread, and on "Check again".

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use avcode_events::{ThreadActivity, ThreadId, ThreadSummary};
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::WorkspaceView;
mod rebind;
use crate::surface::banner;
use crate::surface::texture_button::{Tone, adopt};
use crate::theme::scale::{icon, radius, space, typography};
use crate::theme::tokens::{Palette, StateKind};

/// Answers whether a saved working folder still exists. The window asks the
/// disk; off-screen scenes pass a probe so prepared folders read as present
/// unless a scene asks for the missing state.
type FolderProbe = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// The probe the app uses: an absolute path to a folder on disk.
fn on_disk() -> FolderProbe {
    Arc::new(|path: &Path| path.is_absolute() && path.is_dir())
}

/// A turn ended between two summaries of one thread: the harness may have
/// moved or removed its working folder, so the folders are looked at again.
fn turn_ended(before: ThreadActivity, after: ThreadActivity) -> bool {
    use ThreadActivity::{
        Failed, Idle, Interrupted, Running, Stalled, WaitingForChildren, WaitingForPermission,
        WaitingForQuestion,
    };
    matches!(
        before,
        Running | Stalled | WaitingForPermission | WaitingForQuestion | WaitingForChildren
    ) && matches!(after, Idle | Failed | Interrupted)
}

/// The folders among `paths` that the probe does not find.
fn missing_among(paths: HashSet<String>, exists: &dyn Fn(&Path) -> bool) -> HashSet<String> {
    paths
        .into_iter()
        .filter(|path| !exists(Path::new(path)))
        .collect()
}

pub(super) struct Folders {
    requested: HashSet<String>,
    rebind: HashMap<ThreadId, rebind::Rebind>,
    missing: HashSet<String>,
    check: Option<Task<()>>,
    probe: FolderProbe,
}

impl Default for Folders {
    fn default() -> Self {
        Self {
            requested: HashSet::new(),
            rebind: HashMap::new(),
            missing: HashSet::new(),
            check: None,
            probe: on_disk(),
        }
    }
}

impl Folders {
    #[cfg(feature = "snapshots")]
    pub(super) fn set_probe(&mut self, probe: FolderProbe) {
        self.probe = probe;
        // The next check runs with the new probe, whatever was asked before.
        self.requested.clear();
    }

    pub(super) fn missing(&self, path: Option<&str>) -> bool {
        path.is_some_and(|path| self.missing.contains(path))
    }

    pub(super) fn rejected(&mut self, path: String) {
        // A check started before this rejection can describe an older folder.
        self.check = None;
        self.missing.insert(path);
    }

    /// Takes a probe's answer; whether a folder came or went.
    fn checked(&mut self, missing: HashSet<String>) -> bool {
        self.check = None;
        let changed = self.missing != missing;
        self.missing = missing;
        changed
    }
}

impl WorkspaceView {
    /// Whether `summary` ends a turn of a thread the window knows.
    pub(in crate::view) fn ends_turn(&self, summary: &ThreadSummary) -> bool {
        self.summary(&summary.info.id)
            .is_some_and(|row| turn_ended(row.activity, summary.activity))
    }

    pub(crate) fn check_working_folders(&mut self, force: bool, cx: &mut Context<Self>) {
        let paths: HashSet<_> = self
            .shell
            .summaries
            .values()
            .filter_map(|thread| thread.working_directory.clone())
            .collect();
        let folders = &mut self.shell.folders;
        if !force && paths == folders.requested {
            return;
        }
        folders.requested.clone_from(&paths);
        self.shell.clock.folders_looked();
        let folders = &mut self.shell.folders;
        let probe = Arc::clone(&folders.probe);
        let check = cx.background_spawn(async move { missing_among(paths, probe.as_ref()) });
        folders.check = Some(cx.spawn(async move |this, cx| {
            let missing = check.await;
            let _ = this.update(cx, |view, cx| {
                if view.shell.folders.checked(missing) {
                    view.shell.clock.folder_redrew();
                    cx.notify();
                }
            });
        }));
    }

    /// Off-screen scenes decide which prepared folders exist.
    #[cfg(feature = "snapshots")]
    pub(crate) fn set_snapshot_folder_probe(
        &mut self,
        exists: impl Fn(&Path) -> bool + Send + Sync + 'static,
        cx: &mut Context<Self>,
    ) {
        self.shell.folders.set_probe(Arc::new(exists));
        self.check_working_folders(true, cx);
    }

    /// Off-screen checks that move real folders ask the disk, as the app does.
    #[cfg(feature = "snapshots")]
    pub(crate) fn use_disk_for_snapshot_folders(&mut self, cx: &mut Context<Self>) {
        self.shell.folders.set_probe(on_disk());
        self.check_working_folders(true, cx);
    }

    pub(in crate::view) fn missing_folder(&self, path: Option<&str>) -> bool {
        self.shell.folders.missing(path)
    }

    pub(in crate::view) fn folder_rejected(&mut self, id: &ThreadId) {
        if let Some(path) = self
            .summary(id)
            .and_then(|row| row.working_directory.clone())
        {
            self.shell.folders.rejected(path);
        }
    }

    pub(in crate::view) fn folder_notice(
        &self,
        id: &ThreadId,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let path = self.summary(id)?.working_directory.as_deref()?;
        if !self.missing_folder(Some(path)) {
            return None;
        }
        let colors = cx.theme();
        let attention = Palette::of(cx).state.tone(StateKind::Attention);
        let message = h_flex()
            .gap(space::SM)
            .child(
                svg()
                    .path("icons/triangle-alert.svg")
                    .size(icon::XS)
                    .flex_none()
                    .text_color(attention.mark),
            )
            .child(
                div()
                    .id("working-folder-message")
                    .test_support()
                    .min_w_0()
                    .text_size(typography::LABEL.size)
                    .line_height(typography::LABEL.line_height)
                    .text_color(attention.foreground)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Working folder is missing"),
            );
        let recheck = Button::new("recheck-working-folder")
            .small()
            .label("Check again")
            .on_click(cx.listener(|this, _, _, cx| this.check_working_folders(true, cx)));
        let recheck = adopt(
            "recheck-working-folder",
            recheck,
            Tone::Raised,
            radius::SM,
            cx,
        );
        Some(
            v_flex()
                .id("working-folder-missing")
                .test_support()
                .role(Role::Alert)
                .flex_none()
                .gap(space::XS)
                .px(space::XL)
                .py(space::SM)
                .bg(attention.background)
                .border_b_1()
                .border_color(attention.border)
                .child(banner(message, [
                    recheck.into_any_element(),
                    self.rebind_button(id, cx).into_any_element(),
                ]))
                .child(
                    div()
                        .text_size(typography::SMALL.size)
                        .text_color(colors.muted_foreground)
                        .child("Restore the folder or choose another one. Changing this thread’s folder starts a fresh harness session."),
                )
                .children(self.rebind_notice(id).map(|notice| {
                    div().text_size(typography::SMALL.size)
                        .text_color(attention.foreground).child(notice)
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use avcode_events::ThreadActivity;

    use super::{Folders, HashSet, missing_among, turn_ended};

    #[test]
    fn only_the_end_of_a_turn_looks_at_the_folders_again() {
        use ThreadActivity::{Failed, Idle, Interrupted, Running, WaitingForPermission};
        assert!(turn_ended(Running, Idle));
        assert!(turn_ended(WaitingForPermission, Interrupted));
        assert!(turn_ended(Running, Failed));
        assert!(!turn_ended(Idle, Idle), "an idle summary again is no turn");
        assert!(!turn_ended(Running, WaitingForPermission));
        assert!(!turn_ended(Idle, Running));
    }

    #[test]
    fn a_rejection_reports_the_affected_folder_and_recheck_can_clear_it() {
        let mut folders = Folders::default();
        folders.rejected("/missing".into());
        assert!(folders.missing(Some("/missing")));
        assert!(!folders.missing(Some("/other")));
        assert!(!folders.missing(None));
        folders.checked(HashSet::new());
        assert!(!folders.missing(Some("/missing")));
    }

    #[test]
    fn only_the_folders_the_probe_does_not_find_are_missing() {
        let paths: HashSet<String> = ["/kept", "/moved", "relative"]
            .into_iter()
            .map(String::from)
            .collect();
        let missing = missing_among(paths, &|path: &Path| path == Path::new("/kept"));
        let expected: HashSet<String> = ["/moved", "relative"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(missing, expected);
    }
}

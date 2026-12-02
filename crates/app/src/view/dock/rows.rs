//! The rows of each shelf, built from the window's state: the same list is
//! drawn and walked by the keyboard, so a key always picks the row it shows.

use avcode_events::{DriverSpec, PermissionMode, ThreadId};

use super::super::WorkspaceView;
use crate::composer::dock::shelf::{Pick, Row, Shelf};
use crate::{new_thread, permission_mode};

impl WorkspaceView {
    pub(in crate::view) fn shelf_rows(&self, shelf: Shelf) -> Vec<Row> {
        match shelf {
            Shelf::Mode => self.mode_rows(),
            Shelf::Folder => self.folder_rows(),
            Shelf::Harness => self.harness_rows(),
            Shelf::Agents => Vec::new(),
        }
    }

    /// The mode in force where the dock is, its ceiling and its thread.
    pub(in crate::view) fn dock_mode(
        &self,
    ) -> Option<(PermissionMode, PermissionMode, Option<ThreadId>)> {
        if let Some(draft) = &self.new_thread.draft {
            let limit = self.parent_limit(draft.parent.as_ref());
            return Some((draft.mode.min(limit), limit, None));
        }
        let tab = &self.tabs[self.active_index()?];
        let copy = tab.copy.borrow();
        let mode = copy.mode();
        let effective = if copy.has_saved_mode() {
            mode.effective
        } else {
            self.summary(&tab.info.id)
                .map_or(mode.effective, |summary| summary.permission_mode)
        };
        let limit = self.parent_limit(tab.info.parent.as_ref());
        Some((effective, limit, Some(tab.info.id.clone())))
    }

    fn mode_rows(&self) -> Vec<Row> {
        let Some((mode, limit, thread)) = self.dock_mode() else {
            return Vec::new();
        };
        let selected = permission_mode::displayed(mode);
        let antigravity = matches!(self.dock_driver(), Some(DriverSpec::Antigravity));
        permission_mode::choices(limit)
            .map(|choice| {
                if antigravity && choice == PermissionMode::ReadOnly {
                    return Row {
                        enabled: false,
                        selected: selected == choice,
                        ..Row::plain(
                            "mode-Read only",
                            "Read only",
                            "Unavailable · avcode cannot verify read-only enforcement in Antigravity.",
                            Pick::Nothing,
                        )
                    };
                }
                Row {
                    selected: choice == selected,
                    caution: choice == PermissionMode::FullAccess,
                    ..Row::plain(
                        format!("mode-{}", permission_mode::label(choice)),
                        permission_mode::label(choice),
                        permission_mode::meaning(choice),
                        Pick::Mode(choice, thread.clone()),
                    )
                }
            })
            .collect()
    }

    fn folder_rows(&self) -> Vec<Row> {
        let home = std::env::home_dir();
        let current = self
            .new_thread
            .folder
            .as_deref()
            .and_then(std::path::Path::to_str)
            .map(str::to_owned);
        let mut folders = self.shell.preferences.value.recent_folders.clone();
        if let Some(current) = &current
            && !folders.contains(current)
        {
            folders.insert(0, current.clone());
        }
        folders
            .into_iter()
            .enumerate()
            .map(|(index, folder)| {
                let path = std::path::Path::new(&folder);
                let name = path
                    .file_name()
                    .map_or_else(|| folder.clone(), |name| name.to_string_lossy().into());
                Row {
                    selected: current.as_deref() == Some(folder.as_str()),
                    ..Row::plain(
                        format!("folder-row-{index}"),
                        name,
                        new_thread::folder_label(path, home.as_deref()),
                        Pick::Folder(folder),
                    )
                }
            })
            .chain(std::iter::once(Row::plain(
                "add-folder",
                "Add another folder…",
                "⌘O",
                Pick::AddFolder,
            )))
            .collect()
    }
}

//! Pure directory-navigation state and filesystem listing for the in-app
//! working folder navigator (`⌘O`).

use std::io;
use std::path::{Path, PathBuf};

/// One navigable subdirectory shown inside the directory navigator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DirEntry {
    pub(super) name: String,
    pub(super) path: PathBuf,
    pub(super) has_children: bool,
}

/// Pure navigation state for browsing local directories in-app.
#[derive(Debug)]
pub(super) struct DirBrowser {
    pub(super) current: PathBuf,
    pub(super) home: Option<PathBuf>,
    pub(super) entries: Vec<DirEntry>,
    pub(super) query: String,
    pub(super) selected: usize,
}

impl DirBrowser {
    /// Start browsing at `initial` (falling back to `home` or `/`).
    pub(super) fn new(initial: PathBuf, home: Option<PathBuf>, entries: Vec<DirEntry>) -> Self {
        Self {
            current: initial,
            home,
            entries,
            query: String::new(),
            selected: 0,
        }
    }

    /// Replace the current directory and its subdirectories, resetting filter and selection.
    pub(super) fn navigate(&mut self, dir: PathBuf, entries: Vec<DirEntry>) {
        self.current = dir;
        self.entries = entries;
        self.query.clear();
        self.selected = 0;
    }

    /// Update the live filter query and clamp selection to the filtered results.
    pub(super) fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected = 0;
    }

    /// Directories matching the current filter (dot-directories stay hidden unless
    /// the query starts with `.`).
    pub(super) fn filtered(&self) -> Vec<&DirEntry> {
        let query = self.query.trim();
        let show_hidden = query.starts_with('.');
        let needle = query.to_lowercase();
        self.entries
            .iter()
            .filter(|entry| {
                if !show_hidden && entry.name.starts_with('.') {
                    return false;
                }
                needle.is_empty() || entry.name.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Move the highlighted row by `step` with wrap-around.
    pub(super) fn move_selection(&mut self, step: i32) {
        let len = self.filtered().len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let current = self.selected.min(len - 1) as isize;
        let next = (current + step as isize).rem_euclid(len as isize);
        self.selected = next as usize;
    }

    /// The currently highlighted directory entry, if any.
    pub(super) fn selected_entry(&self) -> Option<&DirEntry> {
        let list = self.filtered();
        list.get(self.selected.min(list.len().saturating_sub(1)))
            .copied()
    }

    /// Parent directory above [`Self::current`], if one exists.
    pub(super) fn parent(&self) -> Option<PathBuf> {
        self.current.parent().map(Path::to_path_buf)
    }

    /// Display path prefix ending with `/`, substituting `~` for the user's home directory.
    pub(super) fn display_prefix(&self) -> String {
        let label = crate::new_thread::folder_label(&self.current, self.home.as_deref());
        if label.ends_with('/') {
            label
        } else {
            format!("{label}/")
        }
    }

    /// Path chosen when the person confirms `Add ⌘↵`: if sitting at the home
    /// root with a highlighted subdirectory, picks that subdirectory; otherwise
    /// adds the currently open directory itself.
    pub(super) fn target_to_add(&self) -> PathBuf {
        let at_home = self.home.as_deref() == Some(self.current.as_path());
        if at_home && let Some(entry) = self.selected_entry() {
            return entry.path.clone();
        }
        self.current.clone()
    }
}

/// Read immediate subdirectories of `dir`, sorted case-insensitively.
pub(super) fn read_subdirectories(dir: &Path) -> io::Result<Vec<DirEntry>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir()
            && let Some(name) = name.to_str()
        {
            entries.push(DirEntry {
                name: name.to_owned(),
                has_children: has_subdirectory(&path),
                path,
            });
        }
    }
    entries.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(entries)
}

fn has_subdirectory(dir: &Path) -> bool {
    let Ok(read) = std::fs::read_dir(dir) else {
        return false;
    };
    read.filter_map(Result::ok).take(64).any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| !name.starts_with('.'))
            && entry.path().is_dir()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries(base: &str) -> Vec<DirEntry> {
        [".git", "Applications", "Desktop", "dev", "Documents"]
            .into_iter()
            .map(|name| DirEntry {
                name: name.to_owned(),
                path: PathBuf::from(format!("{base}/{name}")),
                has_children: name == "dev",
            })
            .collect()
    }

    #[test]
    fn a_failed_read_is_distinct_from_an_empty_directory() {
        let root = tempfile::tempdir().unwrap();
        let listing = read_subdirectories(&root.path().join("missing"));
        assert_eq!(listing.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(read_subdirectories(root.path()).unwrap().is_empty());
    }

    #[test]
    fn hides_dot_directories_unless_query_starts_with_dot() {
        let home = PathBuf::from("/Users/alex");
        let mut browser = DirBrowser::new(home.clone(), Some(home), sample_entries("/Users/alex"));
        let names: Vec<_> = browser.filtered().into_iter().map(|e| &e.name).collect();
        assert_eq!(names, vec!["Applications", "Desktop", "dev", "Documents"]);

        browser.set_query(".g".into());
        let hidden: Vec<_> = browser.filtered().into_iter().map(|e| &e.name).collect();
        assert_eq!(hidden, vec![".git"]);
    }

    #[test]
    fn filters_case_insensitively_and_wraps_selection() {
        let home = PathBuf::from("/Users/alex");
        let mut browser = DirBrowser::new(home.clone(), Some(home), sample_entries("/Users/alex"));
        browser.set_query("d".into());
        assert_eq!(browser.filtered().len(), 3);
        assert_eq!(
            browser.selected_entry().map(|e| e.name.as_str()),
            Some("Desktop")
        );

        browser.move_selection(-1);
        assert_eq!(
            browser.selected_entry().map(|e| e.name.as_str()),
            Some("Documents")
        );
        browser.move_selection(1);
        assert_eq!(
            browser.selected_entry().map(|e| e.name.as_str()),
            Some("Desktop")
        );
    }

    #[test]
    fn target_to_add_picks_highlighted_at_home_and_current_deeper() {
        let home = PathBuf::from("/Users/alex");
        let mut browser = DirBrowser::new(home.clone(), Some(home), sample_entries("/Users/alex"));
        assert_eq!(browser.display_prefix(), "~/");
        assert_eq!(
            browser.target_to_add(),
            PathBuf::from("/Users/alex/Applications")
        );

        browser.navigate(PathBuf::from("/Users/alex/dev"), Vec::new());
        assert_eq!(browser.display_prefix(), "~/dev/");
        assert_eq!(browser.target_to_add(), PathBuf::from("/Users/alex/dev"));
        assert_eq!(browser.parent(), Some(PathBuf::from("/Users/alex")));
    }
}

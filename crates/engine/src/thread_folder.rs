//! Checks whether all paths in a request stay within the thread's folder.

use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use avcode_events::DriverSpec;

#[derive(Debug)]
pub(crate) enum ThreadFolder {
    Scripted,
    Harness(PathBuf),
}

impl ThreadFolder {
    pub(crate) fn select(driver: &DriverSpec, folder: Option<&str>) -> Result<Self, String> {
        if matches!(driver, DriverSpec::Scripted { .. } | DriverSpec::Unknown) {
            return Ok(Self::Scripted);
        }
        let folder = folder
            .map(Path::new)
            .filter(|path| path.is_absolute() && path.is_dir())
            .ok_or_else(|| {
                "Choose an absolute, existing working folder for this thread.".to_owned()
            })?;
        Ok(Self::Harness(folder.to_owned()))
    }

    pub(crate) fn contains(&self, paths: &[String]) -> bool {
        !paths.is_empty() && paths.iter().all(|path| self.contains_path(path))
    }

    fn contains_path(&self, path: &str) -> bool {
        if path.is_empty() || path.starts_with('~') || path.contains('\0') {
            return false;
        }
        let folder = match self {
            Self::Scripted => Path::new("/project"),
            Self::Harness(folder) => folder.as_path(),
        };
        let path = folder.join(path);
        if matches!(self, Self::Scripted) {
            return normalize(&path).is_some_and(|path| below(&path, folder));
        }
        // Resolve existing links before allowing even a new file. No filesystem
        // access is needed for requests the policy would never allow by path.
        let Some(root) = folder.canonicalize().ok() else {
            return false;
        };
        physical_path(&path).is_some_and(|path| below(&path, &root))
    }
}

fn below(path: &Path, root: &Path) -> bool {
    path != root && path.starts_with(root)
}

fn normalize(path: &Path) -> Option<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::Normal(_) => normalized.push(component),
            Component::CurDir => {}
            Component::ParentDir if normalized.pop() => {}
            _ => return None,
        }
    }
    Some(normalized)
}

fn physical_path(path: &Path) -> Option<PathBuf> {
    let mut existing = path;
    let mut missing = Vec::new();
    let mut resolved = loop {
        match existing.symlink_metadata() {
            Ok(_) => break existing.canonicalize().ok()?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                missing.push(existing.file_name()?);
                existing = existing.parent()?;
            }
            Err(_) => return None,
        }
    };
    let metadata = resolved.metadata().ok()?;
    if has_multiple_links(&metadata) || (!missing.is_empty() && !metadata.is_dir()) {
        return None;
    }
    resolved.extend(missing.into_iter().rev());
    Some(resolved)
}

#[cfg(unix)]
fn has_multiple_links(metadata: &std::fs::Metadata) -> bool {
    metadata.is_file() && metadata.nlink() > 1
}

#[cfg(not(unix))]
fn has_multiple_links(metadata: &std::fs::Metadata) -> bool {
    // Until this platform exposes a link count, existing regular files ask.
    metadata.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripted_paths_use_component_boundaries_and_handle_unjudged_paths() {
        let folder = ThreadFolder::Scripted;
        assert!(folder.contains(&["src/../file".into(), "/project/other".into()]));
        for path in [
            "",
            ".",
            "/project",
            "../outside",
            "/project-other/file",
            "~/file",
            "/../project/file",
        ] {
            assert!(!folder.contains(&[path.into()]), "{path}");
        }
        assert!(!folder.contains(&[]));
    }

    #[cfg(unix)]
    #[test]
    fn paths_through_a_link_to_another_folder_are_outside() {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(home.path(), folder.path().join("link")).unwrap();
        std::os::unix::fs::symlink(home.path().join("missing"), folder.path().join("dangling"))
            .unwrap();
        let folder = ThreadFolder::Harness(folder.path().into());
        assert!(folder.contains(&["file".into()]));
        assert!(!folder.contains(&["link/new".into()]));
        assert!(!folder.contains(&["dangling".into()]));
    }

    #[cfg(unix)]
    #[test]
    fn physical_paths_stay_strictly_below_the_root_and_exclude_hard_links() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("work");
        let sibling = base.path().join("work-old");
        let alias = base.path().join("alias");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        std::fs::write(sibling.join("notes"), "notes").unwrap();
        std::fs::hard_link(sibling.join("notes"), root.join("linked")).unwrap();
        let folder = ThreadFolder::Harness(alias.clone());
        assert!(folder.contains(&["new/note".into()]));
        for path in [
            ".".into(),
            alias.to_string_lossy().into_owned(),
            root.to_string_lossy().into_owned(),
            sibling.join("notes").to_string_lossy().into_owned(),
            "missing/../../outside".into(),
            "linked".into(),
        ] {
            assert!(!folder.contains(std::slice::from_ref(&path)), "{path}");
        }
    }
}

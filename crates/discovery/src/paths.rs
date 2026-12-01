use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{Environment, Harness};

pub(crate) const SYSTEM_BINS: &[&str] =
    &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"];

pub(crate) fn search_dirs(
    harness: Harness,
    environment: &Environment,
    node_bins: &[PathBuf],
) -> Vec<PathBuf> {
    let specific: &[&str] = match harness {
        Harness::ClaudeCode => &[".claude/local"],
        Harness::Codex => &[".codex/bin", ".cargo/bin"],
        Harness::Antigravity => &[".gemini/bin", ".antigravity/antigravity/bin"],
        Harness::Unknown => return Vec::new(),
    };
    let package_bins: &[&str] = match harness {
        Harness::Antigravity => &[],
        _ => &[
            ".npm-global/bin",
            ".volta/bin",
            ".bun/bin",
            "Library/pnpm",
            ".local/share/pnpm",
            ".asdf/shims",
            ".local/share/mise/shims",
        ],
    };
    let home_bins = [".local/bin"]
        .into_iter()
        .chain(specific.iter().copied())
        .chain(package_bins.iter().copied());
    let mut seen = HashSet::new();
    environment
        .path
        .iter()
        .cloned()
        .chain(environment.additional_bins.iter().cloned())
        .chain(home_bins.map(|dir| environment.home.join(dir)))
        .chain(
            node_bins
                .iter()
                .filter(|_| harness != Harness::Antigravity)
                .cloned(),
        )
        .chain(environment.system_bins.iter().cloned())
        .filter(|dir| dir.is_absolute() && seen.insert(dir.clone()))
        .collect()
}

pub(crate) fn node_bins(home: &Path) -> Vec<PathBuf> {
    let mut bins = Vec::new();
    for root in [
        ".local/share/fnm",
        "Library/Application Support/fnm",
        ".fnm",
    ] {
        bins.push(home.join(root).join("aliases/default/bin"));
        let versions = home.join(root).join("node-versions");
        bins.extend(version_bins(
            &versions,
            &names(&versions),
            "installation/bin",
        ));
    }
    for root in [
        ".nvm/versions/node",
        ".local/share/mise/installs/node",
        ".asdf/installs/nodejs",
    ] {
        let versions = home.join(root);
        bins.extend(version_bins(&versions, &names(&versions), "bin"));
    }
    bins
}

fn names(directory: &Path) -> Vec<OsString> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .collect()
}

fn version_bins(root: &Path, names: &[OsString], suffix: &str) -> Vec<PathBuf> {
    let mut versions: Vec<_> = names
        .iter()
        .filter_map(|name| {
            let text = name.to_str()?;
            let version = text.strip_prefix('v').unwrap_or(text);
            let parts = version
                .split('.')
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            Some((parts, name))
        })
        .collect();
    versions.sort_unstable_by(|a, b| b.cmp(a));
    versions
        .into_iter()
        .map(|(_, name)| root.join(name).join(suffix))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_order_is_explicit_and_harness_specific() {
        let home = PathBuf::from("/home/example");
        let mut environment = Environment::macos(
            home.clone(),
            vec!["/custom/bin".into(), "relative".into(), "".into()],
            "/probe".into(),
        );
        environment.additional_bins = vec!["/npm/bin".into(), "/custom/bin".into()];
        let codex = search_dirs(Harness::Codex, &environment, &[home.join(".nvm/bin")]);
        assert_eq!(
            codex[..4],
            [
                "/custom/bin".into(),
                "/npm/bin".into(),
                home.join(".local/bin"),
                home.join(".codex/bin")
            ]
        );
        assert!(codex.contains(&home.join(".nvm/bin")));
        assert_eq!(
            codex[codex.len() - SYSTEM_BINS.len()..],
            SYSTEM_BINS.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
        let antigravity = search_dirs(Harness::Antigravity, &environment, &[home.join(".nvm/bin")]);
        assert!(antigravity.contains(&home.join(".gemini/bin")));
        assert!(antigravity.contains(&home.join(".antigravity/antigravity/bin")));
        assert!(!antigravity.contains(&home.join(".nvm/bin")));
        assert!(
            codex
                .iter()
                .chain(&antigravity)
                .all(|dir| dir.is_absolute())
        );
    }

    #[test]
    fn node_versions_are_ordered_numerically() {
        let names = ["v9.0.0", "v20.2.0", "v20.10.0", ".downloads"].map(OsString::from);
        assert_eq!(
            version_bins(Path::new("/versions"), &names, "bin"),
            [
                PathBuf::from("/versions/v20.10.0/bin"),
                PathBuf::from("/versions/v20.2.0/bin"),
                PathBuf::from("/versions/v9.0.0/bin"),
            ]
        );
    }
}

//! Versioned records. Tabs separate fields and percent escapes preserve arbitrary paths.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};

use avcode_events::{DriverSpec, Harness, ThreadId};

use super::{Appearance, Change, Grouping, Preferences, Sort};
use crate::composer::dock::harness_tab::HarnessTab;

const VERSION: &str = "avcode preferences 1";

pub(super) fn encode(prefs: &Preferences) -> String {
    let mut text = format!("{VERSION}\n");
    if let Some(width) = prefs.sidebar_width {
        let _ = writeln!(text, "width\t{width}");
    }
    let _ = writeln!(text, "visible\t{}", prefs.sidebar_visible);
    let _ = writeln!(
        text,
        "grouping\t{}",
        match prefs.grouping {
            Grouping::Folder => "folder",
            Grouping::Flat => "flat",
        }
    );
    let _ = writeln!(
        text,
        "sort\t{}",
        match prefs.sort {
            Sort::Activity => "activity",
            Sort::Created => "created",
        }
    );
    let _ = writeln!(
        text,
        "appearance\t{}",
        match prefs.appearance {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
    );
    for folder in &prefs.collapsed {
        let _ = writeln!(
            text,
            "collapsed\t{}",
            escape(folder.as_deref().unwrap_or(""))
        );
    }
    for parent in &prefs.collapsed_parents {
        let _ = writeln!(text, "collapsed-parent\t{}", escape(parent.as_str()));
    }
    for folder in &prefs.recent_folders {
        let _ = writeln!(text, "recent\t{}", escape(folder));
    }
    for (folder, driver) in &prefs.last_driver {
        let (kind, script) = match driver {
            DriverSpec::Claude => ("claude", ""),
            DriverSpec::Codex => ("codex", ""),
            DriverSpec::Antigravity => ("antigravity", ""),
            DriverSpec::Scripted { script } => ("demo", script.as_str()),
            DriverSpec::Unknown => continue,
        };
        let _ = writeln!(
            text,
            "harness\t{}\t{kind}\t{}",
            escape(folder),
            escape(script)
        );
    }
    for (tab, model) in &prefs.pinned_models {
        let _ = writeln!(text, "pin\t{tab}\t{}", escape(model));
    }
    for (harness, path) in Harness::KNOWN.into_iter().zip(&prefs.harness_pins) {
        if let Some(path) = path {
            let _ = write!(text, "installation-pin\t{}\t", harness.key());
            for byte in path.as_os_str().as_bytes() {
                let _ = write!(text, "{byte:02x}");
            }
            text.push('\n');
        }
    }
    if let Some(thread) = &prefs.last_thread {
        let _ = writeln!(text, "thread\t{}", escape(thread.as_str()));
    }
    text
}

pub(super) fn decode(text: &str) -> Option<Preferences> {
    if !text.ends_with('\n') {
        return None;
    }
    let mut lines = text.lines();
    if lines.next()? != VERSION {
        return None;
    }
    let mut prefs = Preferences::default();
    let mut seen = [false; 4];
    for line in lines {
        let Some((key, value)) = line.split_once('\t') else {
            continue;
        };
        match (key, value) {
            ("width", value) => {
                if let Ok(width) = value.parse() {
                    prefs.apply(Change::SidebarWidth(width));
                }
            }
            ("visible", value) => {
                prefs.sidebar_visible = value.parse().ok()?;
                seen[0] = true;
            }
            ("grouping", "flat" | "folder") => {
                prefs.grouping = if value == "flat" {
                    Grouping::Flat
                } else {
                    Grouping::Folder
                };
                seen[1] = true;
            }
            ("sort", "activity" | "created") => {
                prefs.sort = if value == "created" {
                    Sort::Created
                } else {
                    Sort::Activity
                };
                seen[2] = true;
            }
            ("appearance", "light" | "dark" | "system") => {
                prefs.appearance = match value {
                    "light" => Appearance::Light,
                    "dark" => Appearance::Dark,
                    _ => Appearance::System,
                };
                seen[3] = true;
            }
            ("collapsed", "") => {
                prefs.collapsed.insert(None);
            }
            ("collapsed", value) => {
                if let Some(folder) = absolute_path(value) {
                    prefs.collapsed.insert(Some(folder));
                }
            }
            ("collapsed-parent", value) => {
                if let Some(id) = unescape(value).filter(|id| !id.is_empty()) {
                    prefs.collapsed_parents.insert(ThreadId::new(id));
                }
            }
            ("thread", value) => {
                prefs.last_thread = unescape(value)
                    .filter(|id| !id.is_empty())
                    .map(ThreadId::new);
            }
            ("recent", value) if prefs.recent_folders.len() < super::RECENT_LIMIT => {
                if let Some(folder) = absolute_path(value)
                    && !prefs.recent_folders.contains(&folder)
                {
                    prefs.recent_folders.push(folder);
                }
            }
            ("pin", value) => {
                if let Some(pin) = pin(value) {
                    prefs.pinned_models.insert(pin);
                }
            }
            ("installation-pin", value) => read_installation_pin(value, &mut prefs),
            ("harness", value) => {
                if let Some((folder, driver)) = folder_driver(value) {
                    prefs.last_driver.insert(folder, driver);
                }
            }
            _ => {}
        }
    }
    seen.into_iter().all(|field| field).then_some(prefs)
}

fn read_installation_pin(value: &str, prefs: &mut Preferences) {
    if let Some((harness, path)) = installation_pin(value) {
        prefs.apply(Change::HarnessPin(harness, Some(path)));
    }
}

fn installation_pin(value: &str) -> Option<(Harness, PathBuf)> {
    let (harness, path) = value.split_once('\t')?;
    if !path.is_ascii() || !path.len().is_multiple_of(2) {
        return None;
    }
    let bytes = (0..path.len())
        .step_by(2)
        .map(|offset| u8::from_str_radix(&path[offset..offset + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    if bytes.contains(&0) {
        return None;
    }
    let harness = Harness::from_key(harness)?;
    let path = PathBuf::from(OsString::from_vec(bytes));
    path.is_absolute().then_some((harness, path))
}

fn folder_driver(value: &str) -> Option<(String, DriverSpec)> {
    let (folder, kind) = value.split_once('\t')?;
    let (kind, script) = kind.split_once('\t')?;
    let folder = absolute_path(folder)?;
    let driver = match kind {
        "claude" => DriverSpec::Claude,
        "codex" => DriverSpec::Codex,
        "antigravity" => DriverSpec::Antigravity,
        "demo" => DriverSpec::Scripted {
            script: unescape(script)?,
        },
        _ => return None,
    };
    Some((folder, driver))
}

/// A pinned model: a tab's key and a model id that is not empty.
fn pin(value: &str) -> Option<(String, String)> {
    let (tab, model) = value.split_once('\t')?;
    HarnessTab::from_key(tab)?;
    let model = unescape(model).filter(|model| !model.trim().is_empty())?;
    Some((tab.to_owned(), model))
}

fn absolute_path(value: &str) -> Option<String> {
    unescape(value).filter(|path| Path::new(path).is_absolute())
}

fn escape(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\t', "%09")
        .replace('\n', "%0A")
        .replace('\r', "%0D")
}

fn unescape(mut value: &str) -> Option<String> {
    let mut decoded = String::new();
    while let Some((before, after)) = value.split_once('%') {
        let (escape, rest) = after.split_at_checked(2)?;
        decoded.push_str(before);
        decoded.push(match escape {
            "25" => '%',
            "09" => '\t',
            "0A" => '\n',
            "0D" => '\r',
            _ => return None,
        });
        value = rest;
    }
    decoded.push_str(value);
    Some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_unicode_and_separators() {
        let mut prefs = Preferences::default();
        prefs.apply(Change::Started(
            "/src/δοκιμή\t%0A\n".into(),
            DriverSpec::Codex,
        ));
        prefs.apply(Change::Started("/src/other".into(), DriverSpec::Claude));
        prefs.apply(Change::ToggleFolder(None));
        prefs.apply(Change::ToggleChildren(ThreadId::new("parent %\t")));
        prefs.apply(Change::ToggleFolder(Some("/src/δοκιμή\t%0A\n".into())));
        prefs.apply(Change::Selected(Some(ThreadId::new("opaque\t%"))));
        prefs.apply(Change::SidebarWidth(312));
        prefs.apply(Change::Appearance(Appearance::Light));
        prefs.apply(Change::Grouping(Grouping::Flat));
        prefs.apply(Change::Sort(Sort::Created));
        prefs.apply(Change::ToggleSidebar);
        prefs.apply(Change::TogglePin("codex".into(), "gpt-5\t%x".into()));
        prefs.apply(Change::TogglePin("demos".into(), "prepared-quick".into()));
        assert_eq!(decode(&encode(&prefs)), Some(prefs));
    }

    #[test]
    fn unknown_versions_are_refused_and_unknown_fields_are_ignored() {
        assert_eq!(decode("avcode preferences 99\nvisible\tfalse"), None);
        assert_eq!(decode("broken"), None);
        let prefs = decode(&format!(
            "{VERSION}\nfuture\tvalue\nwidth\tbad\ncollapsed\t/%🥝\nvisible\tfalse\ngrouping\tfolder\nsort\tactivity\nappearance\tsystem\n"
        ))
        .unwrap();
        assert!(!prefs.sidebar_visible);
        assert!(prefs.sidebar_width.is_none());
        assert!(prefs.collapsed.is_empty());
        let pins = decode(&format!(
            "{VERSION}\nvisible\ttrue\ngrouping\tfolder\nsort\tactivity\nappearance\tsystem\npin\tcodex\tgpt\npin\tpinned\tx\npin\tclaude\t\npin\tdemos\n"
        ))
        .unwrap();
        assert_eq!(
            pins.pinned_models.into_iter().collect::<Vec<_>>(),
            [("codex".to_owned(), "gpt".to_owned())]
        );
    }
}

#[cfg(test)]
#[test]
fn an_installation_pin_preserves_native_paths_and_opens_older_preferences() {
    let old = Preferences::default();
    assert_eq!(
        decode(&encode(&old)).unwrap().harness_pins,
        [None, None, None]
    );
    let mut new = old;
    let path = PathBuf::from(OsString::from_vec(
        b"/Tools/\xff/non-Unicode\tcodex".to_vec(),
    ));
    assert!(new.apply(Change::HarnessPin(Harness::Codex, Some(path))));
    assert!(!new.apply(Change::HarnessPin(
        Harness::ClaudeCode,
        Some("relative".into())
    )));
    assert_eq!(decode(&encode(&new)), Some(new));
}

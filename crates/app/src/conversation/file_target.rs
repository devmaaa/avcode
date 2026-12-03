//! An explicit local file action for tool calls with a workspace.

use std::path::{Path, PathBuf};
use std::process::Command;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::{App, AppContext as _, SharedString};

use crate::surface::press::Press;
use crate::surface::texture_button::{self, Tone};
use crate::theme::scale::radius;

mod link;

pub(crate) fn activate(url: &str, root: Option<&str>, cx: &mut App) {
    let root = root.map(Path::new);
    match link::resolve(url, root) {
        Some(link::Target::Web(url)) => cx.open_url(url),
        Some(link::Target::File(file)) => {
            if let Some(root) = root {
                open(root.to_owned(), file.path, cx);
            }
        }
        None => {}
    }
}

pub(crate) fn link_label(url: &str, root: Option<&str>) -> Option<String> {
    match link::resolve(url, root.map(Path::new))? {
        link::Target::File(file) => Some(file.label()),
        link::Target::Web(url) => Some(url.to_owned()),
    }
}

pub(crate) fn open_button(
    id: (&'static str, usize),
    root: &str,
    path: &str,
    cx: &App,
) -> Press<Button> {
    let root = PathBuf::from(root);
    let path = PathBuf::from(path);
    let button = Button::new(id)
        .small()
        .label("Open file")
        .tooltip("Open in the default text editor")
        .on_click(move |_, _, cx| {
            open(root.clone(), path.clone(), cx);
        })
        .accessibility_label(SharedString::from("Open file in the default text editor"));
    texture_button::adopt(id, button, Tone::Ghost, radius::SM, cx)
}

fn open(root: PathBuf, path: PathBuf, cx: &App) {
    cx.background_spawn(async move {
        let Some(path) = workspace_file(&root, &path) else {
            log::debug!("Could not open a file in the working folder");
            return;
        };
        if !Command::new("/usr/bin/open")
            .arg("-t")
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            log::warn!("The default text editor could not be started");
        }
    })
    .detach();
}

fn workspace_file(root: &Path, path: &Path) -> Option<PathBuf> {
    if !root.is_absolute() {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let path = root.join(path).canonicalize().ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_action_stays_inside_the_working_folder() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("avcode-tool-folder-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        std::fs::write(root.join("in.txt"), "inside")?;
        std::os::unix::fs::symlink("/", root.join("outside"))?;
        assert!(workspace_file(&root, Path::new("in.txt")).is_some());
        assert!(workspace_file(&root, Path::new("outside/etc/hosts")).is_none());
        assert!(workspace_file(&root, Path::new(".")).is_none());
        std::fs::remove_dir_all(root)
    }
}

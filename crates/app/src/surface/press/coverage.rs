//! The guard that keeps every clickable control on the shared press: it
//! reads the app's sources and names each function that makes a library
//! button, or answers a click, without putting it on a [`super::Press`].
//!
//! It reads text, not types, so it is a tripwire rather than a proof: a
//! function passes when it calls one of the press's entry points, and a
//! function that only builds a button for its caller to dress is named in
//! [`HANDED_ON`].

use std::path::Path;

/// The calls that put a control on the shared press: the texture button's
/// entries, the quiet icon button, the dock's pills, the title row's
/// actions and the press itself.
const PRESSED: &[&str] = &[
    "adopt(",
    "adopt_dressed(",
    "adopt_look(",
    "link(",
    "quiet_button(",
    "quiet(",
    "texture(",
    "square(",
    "press(",
    "send(",
    "pressed(",
    "back(",
    "open_button(",
    "keyboard_ring(",
    "tool_face(",
    "tool_button(",
    "pill(",
    "Press::new(",
    "IconButton",
    "RowAction::new(",
];

/// Functions that build a library button or a clickable line and hand it
/// on to a function that puts it on the press.
const HANDED_ON: &[(&str, &str)] = &[
    // Its callers dress it with `tool_face` or `tool_button`.
    ("sidebar.rs", "tool"),
    // `row_face` puts the row's line on the press.
    ("sidebar/rows.rs", "thread_row"),
    // Its callers dress it with `disclosure::pressed` or `folded_text`.
    ("conversation/row.rs", "disclosure"),
    // `folded_text` dresses the disclosure it is given.
    ("conversation/delegation/card.rs", "result_excerpt"),
    ("composer/permission_card/delegation.rs", "review"),
];

/// Functions that answer a click without a press of their own: items of
/// the library's popup menus, which draw their own highlight, and the
/// scrim under a dialog, which is not a control.
const CLICKS_WITHOUT_PRESS: &[(&str, &str)] = &[
    ("sidebar/chrome.rs", "setting"),
    ("view/shell/actions.rs", "menu_action"),
    ("view/shell/switcher_card.rs", "overlay"),
];

/// Every function under `root` (the app's `src`) that leaves a clickable
/// control off the shared press, as `path: fn name: what is wrong`.
pub(crate) fn scan(root: &Path) -> std::io::Result<Vec<String>> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let name = path
                    .strip_prefix(root)
                    .map_or_else(|_| path.clone(), Path::to_path_buf);
                let name = name.to_string_lossy().replace('\\', "/");
                found.extend(unpressed(&name, &std::fs::read_to_string(&path)?));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The functions of one source file, `path` relative to `src`, that leave
/// a clickable control off the press. The press's own module and tests are
/// not read.
pub(crate) fn unpressed(path: &str, source: &str) -> Vec<String> {
    if path.starts_with("surface/") {
        return Vec::new();
    }
    let code = source
        .find("#[cfg(test)]")
        .map_or(source, |end| &source[..end]);
    functions(code)
        .into_iter()
        .filter_map(|(name, body)| verdict(path, name, body))
        .collect()
}

fn verdict(path: &str, name: &str, body: &str) -> Option<String> {
    let listed = |list: &[(&str, &str)]| list.contains(&(path, name));
    let pressed = PRESSED.iter().any(|word| called(body, word));
    if pressed {
        return None;
    }
    if called(body, "Button::new(") && !listed(HANDED_ON) {
        return Some(format!(
            "{path}: fn {name}: a library button off the shared press"
        ));
    }
    let clicks = body.contains(".on_click(");
    (clicks && !listed(CLICKS_WITHOUT_PRESS) && !listed(HANDED_ON))
        .then(|| format!("{path}: fn {name}: answers a click without the shared press"))
}

/// Whether `body` calls `word` as a whole name (not the tail of a longer
/// one, so `IconButton::new(` is not `Button::new(`).
fn called(body: &str, word: &str) -> bool {
    body.match_indices(word).any(|(at, _)| {
        body[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !(before.is_alphanumeric() || before == '_'))
    })
}

/// The file cut into functions: each `fn` line starts one, named by it;
/// what comes before the first is named `<top>`.
fn functions(code: &str) -> Vec<(&str, &str)> {
    let mut starts = vec![(0, "<top>")];
    let mut offset = 0;
    for line in code.split_inclusive('\n') {
        if let Some(name) = function_name(line) {
            starts.push((offset, name));
        }
        offset += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, &(start, name))| {
            let end = starts.get(index + 1).map_or(code.len(), |next| next.0);
            (name, &code[start..end])
        })
        .collect()
}

fn function_name(line: &str) -> Option<&str> {
    let mut rest = line.trim_start();
    if let Some(after) = rest.strip_prefix("pub") {
        rest = match after.strip_prefix('(') {
            Some(scoped) => scoped.split_once(')')?.1,
            None => after,
        }
        .trim_start();
    }
    for qualifier in ["const ", "async ", "unsafe "] {
        rest = rest.strip_prefix(qualifier).unwrap_or(rest);
    }
    let rest = rest.strip_prefix("fn ")?;
    let end = rest.find(['(', '<'])?;
    Some(rest[..end].trim())
}

#[cfg(test)]
mod tests {
    use super::{scan, unpressed};

    #[test]
    fn a_raw_library_button_is_named() {
        let source = "fn copy(cx: &App) -> Button {\n    Button::new(\"copy\").ghost()\n}\n";
        assert_eq!(
            unpressed("diff_view.rs", source),
            ["diff_view.rs: fn copy: a library button off the shared press"]
        );
    }

    #[test]
    fn a_button_on_the_press_passes() {
        let source = "pub(crate) fn copy(cx: &App) -> Press<Button> {\n    \
                      adopt(\"copy\", Button::new(\"copy\"), Tone::Ghost, radius::SM, cx)\n}\n";
        assert!(unpressed("diff_view.rs", source).is_empty());
    }

    #[test]
    fn an_icon_button_is_not_a_library_button() {
        let source = "fn close() -> IconButton {\n    IconButton::new(\"x\", PATH, \"Close\")\n}\n";
        assert!(unpressed("view/x.rs", source).is_empty());
    }

    #[test]
    fn a_plain_element_that_answers_a_click_is_named() {
        let source = "fn row(cx: &App) -> Div {\n    div().on_click(|_, _, _| {})\n}\n";
        assert_eq!(
            unpressed("view/x.rs", source),
            ["view/x.rs: fn row: answers a click without the shared press"]
        );
    }

    #[test]
    fn hand_offs_menus_and_tests_are_not_read() {
        let handed = "pub(super) fn tool(id: Id) -> Button {\n    Button::new(id)\n}\n";
        assert!(unpressed("sidebar.rs", handed).is_empty());
        let menu = "fn setting() -> PopupMenuItem {\n    item.on_click(|_, _, _| {})\n}\n";
        assert!(unpressed("sidebar/chrome.rs", menu).is_empty());
        let tests = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() { Button::new(\"b\"); }\n}\n";
        assert!(unpressed("view/x.rs", tests).is_empty());
    }

    #[test]
    fn every_control_in_the_app_is_on_the_press() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let found = scan(&root).unwrap_or_else(|error| vec![error.to_string()]);
        assert!(found.is_empty(), "{found:#?}");
    }
}

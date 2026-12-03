//! A file path cut in its middle, so the part that tells two paths apart
//! (the folder it sits in and its name) stays: `…/tokens/dark.rs`.

/// The longest a path is shown in a Recessed Well row, in characters.
pub(crate) const ROW_PATH: usize = 24;

/// `path` in at most `max` characters, cut in its middle: the parent folder
/// and name after `…/` when they fit, the name alone after `…/` when it
/// fits, else the name's head and tail around `…`. Characters, not bytes,
/// so no name is cut inside a character.
pub(crate) fn middle(path: &str, max: usize) -> String {
    let length = path.chars().count();
    if length <= max {
        return path.to_owned();
    }
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or(path);
    let tail = parts
        .next()
        .filter(|parent| !parent.is_empty())
        .map_or_else(|| name.to_owned(), |parent| format!("{parent}/{name}"));
    if tail.chars().count() + 2 <= max {
        return format!("…/{tail}");
    }
    if name.chars().count() + 2 <= max {
        return format!("…/{name}");
    }
    let keep = max.saturating_sub(1);
    let head = (keep * 45 / 100).max(6);
    let back = keep.saturating_sub(head).max(6);
    let chars: Vec<char> = name.chars().collect();
    let start: String = chars.iter().take(head).collect();
    let end: String = chars[chars.len().saturating_sub(back)..].iter().collect();
    format!("{start}…{end}")
}

#[cfg(test)]
mod tests {
    use super::middle;

    #[test]
    fn a_path_keeps_its_end_when_cut() {
        let cases = [
            ("crates/app/src/surface.rs", 28, "crates/app/src/surface.rs"),
            (
                "crates/app/src/theme/tokens/dark.rs",
                24,
                "…/tokens/dark.rs",
            ),
            (
                "crates/app/src/theme/tokens/graphite_dark.rs",
                24,
                "…/graphite_dark.rs",
            ),
            (
                "crates/app/src/theme/tokens/anodized_graphite_v12_final_dark.rs",
                24,
                "anodized_g…final_dark.rs",
            ),
            (
                "Đặng/Thị/Ngọc_Hân_Wiśniewska_Kowalczyk.rs",
                12,
                "Ngọc_H…zyk.rs",
            ),
        ];
        for (path, max, shown) in cases {
            assert_eq!(middle(path, max), shown, "{path}");
        }
    }

    #[test]
    fn a_name_alone_or_a_trailing_slash_does_not_panic() {
        assert_eq!(
            middle("a_very_long_name_without_folders.rs", 10),
            "a_very…ers.rs"
        );
        assert_eq!(middle("folder/", 3), "…/");
    }
}

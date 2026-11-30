//! Derives a plain-text title from the first message.

use unicode_segmentation::UnicodeSegmentation as _;

pub const UNTITLED: &str = "New thread";
const MAX_TITLE_CHARS: usize = 80;

pub(crate) fn derive_title(message: &str) -> String {
    let Some(line) = message.lines().find_map(plain_line) else {
        return UNTITLED.into();
    };
    if line.chars().take(MAX_TITLE_CHARS + 1).count() <= MAX_TITLE_CHARS {
        return line;
    }
    let mut remaining = MAX_TITLE_CHARS - 1;
    let mut end = 0;
    for cluster in line.graphemes(true) {
        let Some(left) = remaining.checked_sub(cluster.chars().count()) else {
            break;
        };
        end += cluster.len();
        remaining = left;
    }
    let prefix = &line[..end];
    let boundary = line[prefix.len()..].starts_with(' ');
    let title = if boundary {
        prefix
    } else {
        prefix.rsplit_once(' ').map_or(prefix, |(word, _)| word)
    };
    format!("{}…", title.trim_end())
}

fn plain_line(line: &str) -> Option<String> {
    let line = line.trim_start();
    if line.starts_with("```") || line.starts_with("~~~") {
        return None;
    }
    let line = line
        .find(['.', ')'])
        .filter(|&index| index > 0 && line[..index].bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|index| line[index + 1..].strip_prefix(char::is_whitespace))
        .unwrap_or(line);
    let line = strip_markdown(line);
    let line = line.trim_start_matches(|ch: char| {
        ch.is_whitespace() || ch.is_ascii_punctuation() || "“”‘’—–…«»•".contains(ch)
    });
    let title = line.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then_some(title)
}

fn strip_markdown(mut line: &str) -> String {
    let mut result = String::new();
    while let Some(ch) = line.chars().next() {
        line = &line[ch.len_utf8()..];
        if let Some((label, rest)) = (ch == '[').then(|| link(line)).flatten() {
            result.push_str(&strip_markdown(label));
            line = rest;
        } else if ch == '!' && line.starts_with('[') {
            // The following link supplies the image's alt text.
        } else if ch == '\\' && line.starts_with(|ch: char| ch.is_ascii_punctuation()) {
            result.push_str(&line[..1]);
            line = &line[1..];
        } else if !matches!(ch, '*' | '`' | '~' | '[' | ']' | '<' | '>')
            && (ch != '_'
                || (result.ends_with(char::is_alphanumeric)
                    && line.starts_with(char::is_alphanumeric)))
        {
            result.push(ch);
        }
    }
    result
}

fn link(line: &str) -> Option<(&str, &str)> {
    let (label, suffix) = line.split_once(']')?;
    if let Some(reference) = suffix.strip_prefix('[') {
        return Some((label, reference.split_once(']')?.1));
    }
    let target = suffix.strip_prefix('(')?;
    let mut depth = 1_u32;
    for (index, ch) in target.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some((label, &target[index + 1..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_plain_text_and_respects_word_boundaries() {
        for (message, title) in [
            (
                " \n### Review\t this   change\nDetails",
                "Review this change",
            ),
            (
                "\n```rs\n> Fix **[this](https://example.org/a(b))** `parse_value`",
                "Fix this parse_value",
            ),
            ("  12. — _Add_ an ![example][image]", "Add an example"),
            ("\n\t", UNTITLED),
        ] {
            assert_eq!(derive_title(message), title);
        }
        let prefix = "é".repeat(76);
        assert_eq!(
            derive_title(&format!("{prefix} title")),
            format!("{prefix}…")
        );
        assert_eq!(
            derive_title(&"é".repeat(81)),
            format!("{}…", "é".repeat(79))
        );
    }
}

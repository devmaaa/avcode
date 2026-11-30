//! Recognising Markdown code fences: an opening line, its closing line, a closed block.

/// An opening code fence: its character, its length and whether its language is `chart`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fence {
    byte: u8,
    len: usize,
    pub(crate) chart: bool,
}

/// Read an opening fence line (up to three spaces of indent, three or more backticks or tildes).
pub(crate) fn opening(line: &str) -> Option<Fence> {
    let line = line.trim_end_matches(['\r', '\n']);
    let stripped = line.trim_start_matches(' ');
    if line.len() - stripped.len() > 3 {
        return None;
    }
    let byte = stripped.as_bytes().first().copied()?;
    if byte != b'`' && byte != b'~' {
        return None;
    }
    let len = stripped.bytes().take_while(|&b| b == byte).count();
    if len < 3 {
        return None;
    }
    let info = stripped.get(len..).unwrap_or("").trim();
    if byte == b'`' && info.contains('`') {
        return None;
    }
    let lang = info.split_whitespace().next().unwrap_or("");
    Some(Fence {
        byte,
        len,
        chart: lang.eq_ignore_ascii_case("chart"),
    })
}

/// Whether `line` closes `fence`.
pub(crate) fn closes(fence: Fence, line: &str) -> bool {
    let line = line.trim_end_matches(['\r', '\n']);
    let stripped = line.trim_start_matches(' ');
    if line.len() - stripped.len() > 3 {
        return false;
    }
    let len = stripped.bytes().take_while(|&b| b == fence.byte).count();
    len >= fence.len
        && stripped
            .get(len..)
            .is_some_and(|rest| rest.trim().is_empty())
}

/// Whether the source of a fenced code block includes its closing fence.
pub(crate) fn is_closed(block_source: &str) -> bool {
    let mut lines = block_source.lines();
    let Some(fence) = lines.next().and_then(opening) else {
        return false;
    };
    lines.last().is_some_and(|last| closes(fence, last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_open_and_closed_fences() {
        assert!(!is_closed("```chart\n{\"kind\":\"bar\""));
        assert!(!is_closed("```chart"));
        assert!(!is_closed("```chart\n{\"kind\":\"bar\"}\n``"));
        assert!(is_closed("```chart\n{\"kind\":\"bar\"}\n```"));
        assert!(is_closed("```chart\n{\"kind\":\"bar\"}\n```  \n"));
        assert!(is_closed("~~~chart\n{\"kind\":\"bar\"}\n~~~"));
        assert!(!is_closed("~~~~chart\n{\"kind\":\"bar\"}\n~~~"));
        assert!(!is_closed("```chart\n{}\n~~~"));
    }

    #[test]
    fn reads_the_language_of_an_opening_fence() {
        assert_eq!(opening("```chart\n").map(|f| f.chart), Some(true));
        assert_eq!(opening("   ~~~ CHART extra").map(|f| f.chart), Some(true));
        assert_eq!(opening("```rust").map(|f| f.chart), Some(false));
        assert_eq!(opening("    ```chart"), None);
        assert_eq!(opening("``chart"), None);
        assert_eq!(opening("```a`b"), None);
    }
}

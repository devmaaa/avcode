//! Copying Markdown as text: valid `chart` fences become their title and data table.

use super::cache;
use super::fence;

/// Replace each valid, closed `chart` fence in `markdown` with its title and Markdown
/// table; every other block, an invalid description included, is kept as written.
pub(crate) fn rewrite_markdown_for_copy(markdown: &str) -> String {
    if !markdown.contains("chart") {
        return markdown.to_owned();
    }
    let lines: Vec<&str> = markdown.split_inclusive('\n').collect();
    let mut out = String::with_capacity(markdown.len());
    let mut index = 0;
    while let Some(&line) = lines.get(index) {
        let Some(open) = fence::opening(line) else {
            out.push_str(line);
            index += 1;
            continue;
        };
        let rest = lines.get(index + 1..).unwrap_or(&[]);
        let close = rest
            .iter()
            .position(|l| fence::closes(open, l))
            .map(|at| index + 1 + at);
        if open.chart
            && let Some(close) = close
            && let Ok(chart) = cache::parse_cached(&lines[index + 1..close].concat()).as_ref()
        {
            out.push_str(&chart.markdown_table);
            index = close + 1;
            continue;
        }
        let stop = close.map_or(lines.len(), |close| close + 1);
        lines[index..stop].iter().for_each(|raw| out.push_str(raw));
        index = stop;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_valid_chart_fences_and_keeps_invalid_or_other_fences() {
        let md = "Intro.\n\n```chart\n{\"kind\":\"bar\",\"title\":\"Times\",\"unit\":\"s\",\"labels\":[\"Cold\"],\"series\":[{\"name\":\"Now\",\"values\":[3.1]}]}\n```\n\n```rust\nlet x = 1;\n```\n\n```chart\n{bad json\n```\n";
        let rewritten = rewrite_markdown_for_copy(md);
        assert!(rewritten.starts_with("Intro.\n\n### Times\n"));
        assert!(rewritten.contains("| Cold | 3.1 |"));
        assert!(!rewritten.contains("\"kind\":\"bar\""));
        assert!(rewritten.contains("```rust\nlet x = 1;\n```"));
        assert!(rewritten.contains("```chart\n{bad json\n```"));
    }

    #[test]
    fn keeps_an_unclosed_chart_fence_as_written() {
        let md = "Text\n```chart\n{\"kind\":\"bar\"";
        assert_eq!(rewrite_markdown_for_copy(md), md);
    }
}

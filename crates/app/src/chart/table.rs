//! A chart's data as a GitHub-flavoured Markdown table, with full labels.

use std::fmt::Write as _;

use super::number::format_value;
use super::spec::{ChartKind, ChartSpec};

/// Export a validated chart as a GitHub-Flavored Markdown table (with full labels).
pub(crate) fn to_markdown_table(spec: &ChartSpec) -> String {
    let mut out = String::new();
    if let Some(title) = &spec.title {
        let _ = writeln!(out, "### {title}\n");
    }
    match spec.kind {
        ChartKind::Stats => write_stats_table(&mut out, spec),
        ChartKind::Pie | ChartKind::Donut => write_pie_table(&mut out, spec),
        _ => write_series_table(&mut out, spec),
    }
    out
}

fn write_stats_table(out: &mut String, spec: &ChartSpec) {
    let has_change = spec.tiles.iter().any(|tile| tile.change.is_some());
    if has_change {
        out.push_str("| Metric | Value | Change |\n| --- | --- | --- |\n");
    } else {
        out.push_str("| Metric | Value |\n| --- | --- |\n");
    }
    for tile in &spec.tiles {
        let label = escape_cell(&tile.label);
        let value = escape_cell(&tile.value);
        if has_change {
            let change = tile.change.as_deref().map(escape_cell).unwrap_or_default();
            let _ = writeln!(out, "| {label} | {value} | {change} |");
        } else {
            let _ = writeln!(out, "| {label} | {value} |");
        }
    }
}

fn write_pie_table(out: &mut String, spec: &ChartSpec) {
    let Some(series) = spec.series.first() else {
        return;
    };
    let total: f64 = series.values.iter().sum();
    let value_header = unit_header(&series.name, spec.unit.as_deref());
    let _ = writeln!(out, "| Category | {} | Share |", escape_cell(&value_header));
    out.push_str("| --- | ---: | ---: |\n");
    for (label, &value) in spec.labels.iter().zip(&series.values) {
        let pct = if total > 0.0 {
            format!("{:.1}%", (value / total) * 100.0)
        } else {
            "0%".into()
        };
        let _ = writeln!(
            out,
            "| {} | {} | {pct} |",
            escape_cell(label),
            format_value(value)
        );
    }
}

fn write_series_table(out: &mut String, spec: &ChartSpec) {
    let x_header = spec.x_title.as_deref().unwrap_or("Category");
    let _ = write!(out, "| {}", escape_cell(x_header));
    for series in &spec.series {
        let col = unit_header(&series.name, spec.unit.as_deref());
        let _ = write!(out, " | {}", escape_cell(&col));
    }
    out.push_str(" |\n| ---");
    for _ in &spec.series {
        out.push_str(" | ---:");
    }
    out.push_str(" |\n");
    for (row_index, label) in spec.labels.iter().enumerate() {
        let _ = write!(out, "| {}", escape_cell(label));
        for series in &spec.series {
            let value = series.values.get(row_index).copied().unwrap_or(0.0);
            let _ = write!(out, " | {}", format_value(value));
        }
        out.push_str(" |\n");
    }
}

fn unit_header(name: &str, unit: Option<&str>) -> String {
    match unit.map(str::trim).filter(|u| !u.is_empty()) {
        Some(unit) => format!("{name} ({unit})"),
        None => name.to_owned(),
    }
}

fn escape_cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse::parse;

    #[test]
    fn writes_series_pie_and_stats_tables_with_full_labels() {
        let bar = parse(
            r#"{"kind":"bar","title":"Build times","unit":"s","labels":["Cold | first","Cached"],"series":[{"name":"Before","values":[8.4,0.4]},{"name":"After","values":[3.1,1234.5]}]}"#,
        )
        .expect("bar");
        assert_eq!(
            to_markdown_table(&bar),
            "### Build times\n\n| Category | Before (s) | After (s) |\n| --- | ---: | ---: |\n| Cold \\| first | 8.4 | 3.1 |\n| Cached | 0.4 | 1,234.5 |\n"
        );
        let pie = parse(
            r#"{"kind":"pie","labels":["A","B"],"series":[{"name":"Blocks","values":[3,1]}]}"#,
        )
        .expect("pie");
        assert_eq!(
            to_markdown_table(&pie),
            "| Category | Blocks | Share |\n| --- | ---: | ---: |\n| A | 3 | 75.0% |\n| B | 1 | 25.0% |\n"
        );
        let stats =
            parse(r#"{"kind":"stats","tiles":[{"label":"Cold","value":"3.1 s","change":"-63%"}]}"#)
                .expect("stats");
        assert_eq!(
            to_markdown_table(&stats),
            "| Metric | Value | Change |\n| --- | --- | --- |\n| Cold | 3.1 s | -63% |\n"
        );
    }
}

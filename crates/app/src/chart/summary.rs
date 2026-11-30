//! One-sentence description of a chart derived from its data, for assistive technology.

use super::number::format_value_with_unit;
use super::spec::{ChartKind, ChartSpec};

/// One sentence naming the chart and its largest and smallest values, and for line and
/// area charts the trend of the first series.
pub(crate) fn summary_sentence(spec: &ChartSpec) -> String {
    let heading = spec.title.as_deref().unwrap_or_else(|| spec.kind.label());
    match spec.kind {
        ChartKind::Stats => stats_summary(heading, spec),
        ChartKind::Pie | ChartKind::Donut => pie_summary(heading, spec),
        ChartKind::Bar => series_summary(heading, spec, false),
        ChartKind::Line | ChartKind::Area => series_summary(heading, spec, true),
    }
}

fn stats_summary(heading: &str, spec: &ChartSpec) -> String {
    let items: Vec<String> = spec
        .tiles
        .iter()
        .map(|tile| match &tile.change {
            Some(change) => format!("{} {} ({change})", tile.label, tile.value),
            None => format!("{} {}", tile.label, tile.value),
        })
        .collect();
    format!("{heading}: {}.", items.join(", "))
}

fn pie_summary(heading: &str, spec: &ChartSpec) -> String {
    let Some(series) = spec.series.first() else {
        return format!("{heading}.");
    };
    let total: f64 = series.values.iter().sum();
    if total <= 0.0 {
        return format!("{heading}: {} slices, all zero.", spec.labels.len());
    }
    let mut best = (0usize, f64::NEG_INFINITY);
    for (index, &value) in series.values.iter().enumerate() {
        if value > best.1 {
            best = (index, value);
        }
    }
    let label = spec.labels.get(best.0).map_or("", String::as_str);
    let total_text = format_value_with_unit(total, spec.unit.as_deref());
    format!(
        "{heading}: {} slices totalling {total_text}; the largest is {label} at {:.0}%.",
        spec.labels.len(),
        best.1 / total * 100.0
    )
}

/// The largest or smallest value with its label and, when there are several, its series.
struct Extreme<'a> {
    label: &'a str,
    series: &'a str,
    value: f64,
}

fn series_summary(heading: &str, spec: &ChartSpec, trend: bool) -> String {
    let Some((high, low)) = extremes(spec) else {
        return format!("{heading}.");
    };
    let several = spec.series.len() > 1;
    let unit = spec.unit.as_deref();
    let describe = |point: &Extreme<'_>| {
        let value = format_value_with_unit(point.value, unit);
        if several {
            format!("{} {} ({value})", point.series, point.label)
        } else {
            format!("{} ({value})", point.label)
        }
    };
    if (high.value - low.value).abs() < f64::EPSILON {
        let value = format_value_with_unit(high.value, unit);
        let count = spec.labels.len() * spec.series.len();
        if count == 1 {
            return format!("{heading}: one value, {}.", describe(&high));
        }
        return format!("{heading}: {count} values, all {value}.");
    }
    let trend = trend
        .then(|| first_series_trend(spec))
        .flatten()
        .map(|text| format!("; {text}"))
        .unwrap_or_default();
    format!(
        "{heading}: highest {}, lowest {}{trend}.",
        describe(&high),
        describe(&low)
    )
}

fn extremes(spec: &ChartSpec) -> Option<(Extreme<'_>, Extreme<'_>)> {
    let mut high: Option<Extreme<'_>> = None;
    let mut low: Option<Extreme<'_>> = None;
    for series in &spec.series {
        for (index, &value) in series.values.iter().enumerate() {
            let point = || Extreme {
                label: spec.labels.get(index).map_or("", String::as_str),
                series: &series.name,
                value,
            };
            if high.as_ref().is_none_or(|current| value > current.value) {
                high = Some(point());
            }
            if low.as_ref().is_none_or(|current| value < current.value) {
                low = Some(point());
            }
        }
    }
    Some((high?, low?))
}

fn first_series_trend(spec: &ChartSpec) -> Option<String> {
    let series = spec.series.first()?;
    if series.values.len() < 2 {
        return None;
    }
    let first = *series.values.first()?;
    let last = *series.values.last()?;
    let unit = spec.unit.as_deref();
    let direction = if (last - first).abs() < 1e-9 {
        "steady at"
    } else if last > first {
        "rising from"
    } else {
        "falling from"
    };
    let name = if spec.series.len() > 1 {
        format!("{} ", series.name)
    } else {
        String::new()
    };
    if direction == "steady at" {
        return Some(format!(
            "{name}steady at {}",
            format_value_with_unit(first, unit)
        ));
    }
    Some(format!(
        "{name}{direction} {} to {}",
        format_value_with_unit(first, unit),
        format_value_with_unit(last, unit)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse::parse;

    fn summary(json: &str) -> String {
        summary_sentence(&parse(json).expect("valid chart"))
    }

    #[test]
    fn names_largest_smallest_and_trend() {
        let cases = [
            (
                r#"{"kind":"bar","title":"Build times","unit":"s","labels":["Cold","Cached"],"series":[{"name":"Before","values":[8.4,0.4]},{"name":"After","values":[3.1,0.2]}]}"#,
                "Build times: highest Before Cold (8.4 s), lowest After Cached (0.2 s).",
            ),
            (
                r#"{"kind":"line","title":"p95","unit":"ms","labels":["a","b","c"],"series":[{"values":[9,7,4]}]}"#,
                "p95: highest a (9 ms), lowest c (4 ms); falling from 9 ms to 4 ms.",
            ),
            (
                r#"{"kind":"bar","labels":["a","b"],"series":[{"values":[0,0]}]}"#,
                "Bar chart: 2 values, all 0.",
            ),
            (
                r#"{"kind":"line","labels":["Run 1"],"series":[{"values":[4.2]}]}"#,
                "Line chart: one value, Run 1 (4.2).",
            ),
            (
                r#"{"kind":"bar","labels":["x","y"],"series":[{"values":[-3,5]}]}"#,
                "Bar chart: highest y (5), lowest x (-3).",
            ),
            (
                r#"{"kind":"donut","title":"Share","labels":["A","B"],"series":[{"values":[3,1]}]}"#,
                "Share: 2 slices totalling 4; the largest is A at 75%.",
            ),
            (
                r#"{"kind":"stats","tiles":[{"label":"Cold","value":"3.1 s","change":"-63%"}]}"#,
                "Stats: Cold 3.1 s (-63%).",
            ),
        ];
        for (json, expected) in cases {
            assert_eq!(summary(json), expected);
        }
    }
}

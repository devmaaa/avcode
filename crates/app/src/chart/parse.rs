//! Parsing and validating the JSON body of a `chart` fence into a [`ChartSpec`].

use serde_json::{Map, Value};

use super::number::format_value_with_unit;
use super::spec::{
    ChangeDirection, ChartError, ChartKind, ChartSeries, ChartSpec, MAX_BARS, MAX_BODY_BYTES,
    MAX_POINTS, MAX_SERIES, MAX_SLICES, MAX_TILES, StatTile,
};

/// Parse and validate a `chart` fence body into a [`ChartSpec`].
pub(crate) fn parse(body: &str) -> Result<ChartSpec, ChartError> {
    if body.len() > MAX_BODY_BYTES {
        return Err(ChartError::new(format!(
            "Chart description exceeds the {} KiB limit.",
            MAX_BODY_BYTES / 1024
        )));
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(ChartError::new("Chart description is empty."));
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|err| ChartError::new(format!("Could not parse chart JSON: {err}")))?;
    let Some(obj) = value.as_object() else {
        return Err(ChartError::new("Chart description must be a JSON object."));
    };
    let Some(raw_kind) = obj.get("kind").and_then(Value::as_str) else {
        return Err(ChartError::new("Chart description is missing \"kind\"."));
    };
    let Some(kind) = ChartKind::parse(raw_kind) else {
        return Err(ChartError::new(format!(
            "Unsupported chart kind \"{raw_kind}\"."
        )));
    };
    let unit = opt_string(obj, "unit");
    match kind {
        ChartKind::Stats => validate_stats(obj, unit),
        _ => validate_series_chart(kind, obj, unit),
    }
}

fn validate_stats(obj: &Map<String, Value>, unit: Option<String>) -> Result<ChartSpec, ChartError> {
    let raw_tiles = obj
        .get("tiles")
        .and_then(Value::as_array)
        .ok_or_else(|| ChartError::new("Stat rows need a \"tiles\" array."))?;
    if raw_tiles.is_empty() {
        return Err(ChartError::new("Stat rows need at least one tile."));
    }
    if raw_tiles.len() > MAX_TILES {
        return Err(ChartError::new(format!(
            "Stat rows support at most {MAX_TILES} tiles."
        )));
    }
    let mut tiles = Vec::with_capacity(raw_tiles.len());
    for tile in raw_tiles {
        tiles.push(validate_tile(tile, unit.as_deref())?);
    }
    Ok(ChartSpec {
        kind: ChartKind::Stats,
        title: opt_string(obj, "title"),
        subtitle: opt_string(obj, "subtitle"),
        unit,
        x_title: None,
        y_title: None,
        horizontal: false,
        stacked: false,
        labels: Vec::new(),
        series: Vec::new(),
        tiles,
    })
}

fn validate_tile(value: &Value, unit: Option<&str>) -> Result<StatTile, ChartError> {
    let Some(obj) = value.as_object() else {
        return Err(ChartError::new("Every stat tile must be a JSON object."));
    };
    let label = opt_string(obj, "label")
        .ok_or_else(|| ChartError::new("Every stat tile needs a non-empty label."))?;
    let val = match obj.get("value") {
        Some(Value::String(text)) => {
            let cleaned = clean_inline(text);
            if cleaned.is_empty() {
                return Err(ChartError::new("Every stat tile needs a non-empty value."));
            }
            cleaned
        }
        Some(Value::Number(num)) => {
            let number = num
                .as_f64()
                .filter(|n| n.is_finite())
                .ok_or_else(|| ChartError::new("Stat tile values must be finite numbers."))?;
            format_value_with_unit(number, unit)
        }
        _ => {
            return Err(ChartError::new(
                "Every stat tile needs a string or numeric value.",
            ));
        }
    };
    let direction = match obj.get("direction") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => Some(ChangeDirection::parse(raw).ok_or_else(|| {
            ChartError::new("Stat tile direction must be \"up\", \"down\", or \"flat\".")
        })?),
        Some(_) => {
            return Err(ChartError::new(
                "Stat tile direction must be \"up\", \"down\", or \"flat\".",
            ));
        }
    };
    Ok(StatTile {
        label,
        value: val,
        change: opt_string(obj, "change"),
        direction,
        good: obj.get("good").and_then(Value::as_bool),
    })
}

fn validate_series_chart(
    kind: ChartKind,
    obj: &Map<String, Value>,
    unit: Option<String>,
) -> Result<ChartSpec, ChartError> {
    let raw_labels = obj
        .get("labels")
        .and_then(Value::as_array)
        .ok_or_else(|| ChartError::new("Chart needs a \"labels\" array."))?;
    if raw_labels.is_empty() {
        return Err(ChartError::new("Chart needs at least one label."));
    }
    check_category_limit(kind, raw_labels.len())?;

    let raw_series = obj
        .get("series")
        .and_then(Value::as_array)
        .ok_or_else(|| ChartError::new("Chart needs a \"series\" array."))?;
    check_series_limit(kind, raw_series.len())?;

    let mut labels = Vec::with_capacity(raw_labels.len());
    for (index, item) in raw_labels.iter().enumerate() {
        let Some(text) = item.as_str() else {
            return Err(ChartError::new("Every chart label must be a string."));
        };
        let cleaned = clean_inline(text);
        labels.push(if cleaned.is_empty() {
            format!("Item {}", index + 1)
        } else {
            cleaned
        });
    }

    let mut series = Vec::with_capacity(raw_series.len());
    for (index, entry) in raw_series.iter().enumerate() {
        series.push(validate_series(kind, entry, index, labels.len())?);
    }

    let horizontal = obj
        .get("horizontal")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let stacked = obj.get("stacked").and_then(Value::as_bool).unwrap_or(false);

    Ok(ChartSpec {
        kind,
        title: opt_string(obj, "title"),
        subtitle: opt_string(obj, "subtitle"),
        unit,
        x_title: opt_string(obj, "x_title"),
        y_title: opt_string(obj, "y_title"),
        horizontal: kind == ChartKind::Bar && horizontal,
        stacked: kind == ChartKind::Bar && stacked && series.len() > 1,
        labels,
        series,
        tiles: Vec::new(),
    })
}

fn check_category_limit(kind: ChartKind, count: usize) -> Result<(), ChartError> {
    match kind {
        ChartKind::Bar if count > MAX_BARS => Err(ChartError::new(format!(
            "Bar charts support at most {MAX_BARS} categories per series."
        ))),
        ChartKind::Line | ChartKind::Area if count > MAX_POINTS => Err(ChartError::new(format!(
            "Line and area charts support at most {MAX_POINTS} points per series."
        ))),
        ChartKind::Pie | ChartKind::Donut if count > MAX_SLICES => Err(ChartError::new(format!(
            "Pie and donut charts support at most {MAX_SLICES} slices."
        ))),
        _ => Ok(()),
    }
}

fn check_series_limit(kind: ChartKind, count: usize) -> Result<(), ChartError> {
    if count == 0 {
        return Err(ChartError::new("Chart needs at least one series."));
    }
    if matches!(kind, ChartKind::Pie | ChartKind::Donut) && count > 1 {
        return Err(ChartError::new("Pie and donut charts accept one series."));
    }
    if count > MAX_SERIES {
        return Err(ChartError::new(format!(
            "Chart supports at most {MAX_SERIES} series."
        )));
    }
    Ok(())
}

fn validate_series(
    kind: ChartKind,
    entry: &Value,
    index: usize,
    expected_len: usize,
) -> Result<ChartSeries, ChartError> {
    let Some(obj) = entry.as_object() else {
        return Err(ChartError::new("Every series must be a JSON object."));
    };
    let raw_values = obj
        .get("values")
        .and_then(Value::as_array)
        .ok_or_else(|| ChartError::new(format!("Series {} is missing \"values\".", index + 1)))?;
    if raw_values.len() != expected_len {
        return Err(ChartError::new(format!(
            "Series {} has {} values, expected {expected_len} to match labels.",
            index + 1,
            raw_values.len()
        )));
    }
    let mut values = Vec::with_capacity(raw_values.len());
    for item in raw_values {
        let Some(number) = item.as_f64().filter(|n| n.is_finite()) else {
            return Err(ChartError::new("All chart values must be finite numbers."));
        };
        if matches!(kind, ChartKind::Pie | ChartKind::Donut) && number < 0.0 {
            return Err(ChartError::new(
                "Pie and donut charts require non-negative values.",
            ));
        }
        values.push(number);
    }
    let name = opt_string(obj, "name").unwrap_or_else(|| format!("Series {}", index + 1));
    Ok(ChartSeries { name, values })
}
fn opt_string(obj: &Map<String, Value>, key: &str) -> Option<String> {
    let raw = obj.get(key)?.as_str()?;
    let cleaned = clean_inline(raw);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn clean_inline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bar_chart_and_ignores_unknown_fields() {
        let json = r##"{
            "kind": "bar",
            "title": "Build times",
            "subtitle": "Lower is faster",
            "unit": "s",
            "horizontal": true,
            "color": "#ff00ff",
            "url": "https://example.com",
            "labels": ["Cold", "Incremental", "Cached"],
            "series": [
                {"name": "Before", "values": [8.4, 1.2, 0.4], "extra": 123},
                {"name": "After", "values": [3.1, 0.6, 0.2]}
            ]
        }"##;
        let spec = parse(json).expect("valid bar chart");
        assert_eq!(spec.kind, ChartKind::Bar);
        assert_eq!(spec.title.as_deref(), Some("Build times"));
        assert_eq!(spec.unit.as_deref(), Some("s"));
        assert!(spec.horizontal);
        assert!(!spec.stacked);
        assert_eq!(spec.labels, ["Cold", "Incremental", "Cached"]);
        assert_eq!(spec.series.len(), 2);
        assert_eq!(spec.series[0].name, "Before");
    }

    #[test]
    fn parses_stats_with_string_and_numeric_values() {
        let json = r#"{
            "kind": "stats",
            "unit": "ms",
            "tiles": [
                {"label": "p95", "value": 3.7, "change": "-42%", "direction": "down"},
                {"label": "Status", "value": "Healthy", "direction": "flat"}
            ]
        }"#;
        let spec = parse(json).expect("valid stats");
        assert_eq!(spec.kind, ChartKind::Stats);
        assert_eq!(spec.tiles.len(), 2);
        assert_eq!(spec.tiles[0].value, "3.7 ms");
        assert_eq!(spec.tiles[0].direction, Some(ChangeDirection::Down));
        assert_eq!(spec.tiles[1].value, "Healthy");
    }

    #[test]
    fn rejects_invalid_descriptions_with_clear_reasons() {
        let too_many_points = format!(
            r#"{{"kind":"line","labels":[{}],"series":[{{"values":[{}]}}]}}"#,
            (0..201)
                .map(|i| format!(r#""p{i}""#))
                .collect::<Vec<_>>()
                .join(","),
            (0..201).map(|_| "1").collect::<Vec<_>>().join(",")
        );
        let too_many_bars = format!(
            r#"{{"kind":"bar","labels":[{}],"series":[{{"values":[{}]}}]}}"#,
            (0..41)
                .map(|i| format!(r#""b{i}""#))
                .collect::<Vec<_>>()
                .join(","),
            (0..41).map(|_| "1").collect::<Vec<_>>().join(",")
        );
        let too_many_series = format!(
            r#"{{"kind":"line","labels":["a"],"series":[{}]}}"#,
            (0..13)
                .map(|_| r#"{"values":[1]}"#)
                .collect::<Vec<_>>()
                .join(",")
        );
        let oversized = format!(
            r#"{{"kind":"bar","title":"{}","labels":["a"],"series":[{{"values":[1]}}]}}"#,
            "x".repeat(MAX_BODY_BYTES + 10)
        );

        let cases = [
            ("", "empty"),
            ("{not json", "JSON"),
            (r#"{"labels":["a"],"series":[{"values":[1]}]}"#, "kind"),
            (
                r#"{"kind":"treemap","labels":["a"],"series":[{"values":[1]}]}"#,
                "Unsupported",
            ),
            (
                r#"{"kind":"bar","labels":[],"series":[{"values":[]}]}"#,
                "label",
            ),
            (r#"{"kind":"bar","labels":["a"],"series":[]}"#, "series"),
            (
                r#"{"kind":"bar","labels":["a","b"],"series":[{"values":[1]}]}"#,
                "expected 2",
            ),
            (
                r#"{"kind":"pie","labels":["a","b"],"series":[{"values":[1,-2]}]}"#,
                "non-negative",
            ),
            (
                r#"{"kind":"donut","labels":["a"],"series":[{"values":[1]},{"values":[2]}]}"#,
                "one series",
            ),
            (
                r#"{"kind":"line","labels":["a"],"series":[{"values":[1e400]}]}"#,
                "JSON",
            ),
            (r#"{"kind":"stats","tiles":[]}"#, "tile"),
            (
                r#"{"kind":"stats","tiles":[{"label":"x","value":"1","direction":"sideways"}]}"#,
                "direction",
            ),
            (&too_many_points, "200"),
            (&too_many_bars, "40"),
            (&too_many_series, "12"),
            (&oversized, "16 KiB"),
        ];

        for (input, needle) in cases {
            let err = parse(input).expect_err(&format!("expected error for {input}"));
            assert!(
                err.reason.contains(needle),
                "expected {needle:?} in {:?}",
                err.reason
            );
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let samples: &[&[u8]] = &[
            b"",
            b"{}",
            b"null",
            b"[]",
            b"\x00\xff\xfe",
            b"{\"kind\":\"bar\",\"labels\":[\"\xF0\x9F\x9A\x80\"],\"series\":[{\"values\":[0]}]}",
            b"{\"kind\":\"line\",\"labels\":[\"\xD9\x85\xD8\xB1\xD8\xAD\xD8\xA8\xD8\xA7\"],\"series\":[{\"values\":[-0.0]}]}",
            br#"{"kind":"bar","labels":["a"],"series":[{"values":[1e308]}]}"#,
        ];
        for bytes in samples {
            if let Ok(text) = std::str::from_utf8(bytes) {
                let _ = parse(text);
                let _ = super::super::fence::is_closed(text);
            }
        }
        let mut seed: u64 = 0x5EED_CAFE_1234_5678;
        let alphabet = br#"{}[]:,"0123456789.-eEtruefalsenullkindbarlineareapiedonutstats\n`~ "#;
        for _ in 0..256 {
            let len = (seed % 96) as usize;
            let mut s = String::with_capacity(len);
            for _ in 0..len {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let ch = alphabet[(seed >> 33) as usize % alphabet.len()] as char;
                s.push(ch);
            }
            let _ = parse(&s);
            let _ = super::super::fence::is_closed(&s);
        }
    }
}

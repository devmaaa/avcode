//! Number and label formatting for people: separators, decimals, units, cut labels.

/// Format a number for people: thousands separators, at most three decimals, no `-0`.
pub(crate) fn format_value(value: f64) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let value = if value.abs() < 1e-12 { 0.0 } else { value };
    let negative = value.is_sign_negative();
    let abs = value.abs();
    let decimals = decimal_places(abs);
    let rounded = format!("{abs:.decimals$}");
    let trimmed = trim_fraction(&rounded);
    let with_commas = insert_thousands_separators(&trimmed);
    if negative && with_commas != "0" {
        format!("-{with_commas}")
    } else {
        with_commas
    }
}

/// Format an axis tick compactly (`10K`, `1.2M`) when values are large.
pub(crate) fn format_tick(value: f64) -> String {
    if !value.is_finite() {
        return String::new();
    }
    let value = if value.abs() < 1e-12 { 0.0 } else { value };
    let abs = value.abs();
    if abs >= 1e15 {
        return format!("{value:.1e}");
    }
    let (scaled, suffix) = if abs >= 1e12 {
        (value / 1e12, "T")
    } else if abs >= 1_000_000_000.0 {
        (value / 1_000_000_000.0, "B")
    } else if abs >= 1_000_000.0 {
        (value / 1_000_000.0, "M")
    } else if abs >= 10_000.0 {
        (value / 1_000.0, "K")
    } else {
        return format_value(value);
    };
    format!("{}{suffix}", format_value(scaled))
}

/// Format a value alongside an optional unit (`$42`, `18%`, `8.4 s`).
pub(crate) fn format_value_with_unit(value: f64, unit: Option<&str>) -> String {
    let number = format_value(value);
    let Some(unit) = unit.map(str::trim).filter(|u| !u.is_empty()) else {
        return number;
    };
    if matches!(unit, "$" | "€" | "£" | "¥") {
        if let Some(rest) = number.strip_prefix('-') {
            return format!("-{unit}{rest}");
        }
        return format!("{unit}{number}");
    }
    if matches!(unit, "%" | "°" | "×" | "x") {
        return format!("{number}{unit}");
    }
    format!("{number} {unit}")
}

/// Decimals kept for a magnitude: three below 10 (three significant digits below 1),
/// two below 100 and one above, so no value shows more than three decimals of noise.
fn decimal_places(abs: f64) -> usize {
    if abs >= 100.0 {
        1
    } else if abs >= 10.0 {
        2
    } else if abs >= 1.0 || abs == 0.0 {
        3
    } else {
        let leading_zeros = (-abs.log10().floor()) as usize;
        (leading_zeros + 2).min(12)
    }
}

fn trim_fraction(text: &str) -> String {
    let Some((int_part, frac_part)) = text.split_once('.') else {
        return text.to_owned();
    };
    let trimmed = frac_part.trim_end_matches('0');
    if trimmed.is_empty() {
        int_part.to_owned()
    } else {
        format!("{int_part}.{trimmed}")
    }
}

fn insert_thousands_separators(text: &str) -> String {
    let (int_part, frac_part) = text
        .split_once('.')
        .map_or((text, None), |(i, f)| (i, Some(f)));
    if int_part.len() <= 3 {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + int_part.len() / 3);
    let rem = int_part.len() % 3;
    for (index, byte) in int_part.bytes().enumerate() {
        if index > 0 && (index == rem || (index > rem && (index - rem).is_multiple_of(3))) {
            out.push(',');
        }
        out.push(byte as char);
    }
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

/// A unit spelled out for a sentence (`s` → `seconds`); unknown units stay as written.
pub(crate) fn unit_name(unit: &str) -> &str {
    match unit.trim() {
        "s" | "sec" => "seconds",
        "ms" => "milliseconds",
        "us" | "µs" | "μs" => "microseconds",
        "ns" => "nanoseconds",
        "min" => "minutes",
        "h" => "hours",
        "%" => "percent",
        "B" => "bytes",
        "x" | "×" => "times",
        other => other,
    }
}

/// Cut a label to at most `max_chars` characters with `…`. A path keeps its start and
/// its file name (`crates/engine/…/subagents.rs`), since those tell paths apart; any
/// other label keeps its start.
pub(crate) fn truncate_label(label: &str, max_chars: usize) -> String {
    let count = label.chars().count();
    if count <= max_chars {
        return label.to_owned();
    }
    if max_chars < 2 {
        return "…".chars().take(max_chars).collect();
    }
    if label.contains('/') && max_chars >= 8 {
        let tail = (max_chars - 1) / 2;
        let head = max_chars - 1 - tail;
        let start: String = label.chars().take(head).collect();
        let end: String = label.chars().skip(count - tail).collect();
        return format!("{start}…{end}");
    }
    let cut: String = label.chars().take(max_chars - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers_with_thousands_and_three_significant_decimals() {
        let values = [
            (0.0, "0"),
            (-0.0, "0"),
            (8.4, "8.4"),
            (0.125, "0.125"),
            (0.000_123_4, "0.000123"),
            (0.5, "0.5"),
            (f64::NAN, "—"),
            (1234.56, "1,234.6"),
            (48_500.0, "48,500"),
            (-1_234_567.0, "-1,234,567"),
        ];
        for (value, expected) in values {
            assert_eq!(format_value(value), expected, "{value}");
        }
        let ticks = [
            (48_500.0, "48.5K"),
            (2_500_000.0, "2.5M"),
            (3.2e12, "3.2T"),
            (1e300, "1.0e300"),
            (-0.0, "0"),
        ];
        for (value, expected) in ticks {
            assert_eq!(format_tick(value), expected, "{value}");
        }
        let units = [
            (8.4, "s", "8.4 s"),
            (42.0, "%", "42%"),
            (-1500.0, "$", "-$1,500"),
        ];
        for (value, unit, expected) in units {
            assert_eq!(format_value_with_unit(value, Some(unit)), expected);
        }
    }

    #[test]
    fn truncates_unicode_safely() {
        assert_eq!(truncate_label("Short", 10), "Short");
        assert_eq!(
            truncate_label("Very long crate name here", 10),
            "Very long…"
        );
        assert_eq!(truncate_label("🚀🔥✨🎉🎯", 4), "🚀🔥✨…");
        assert_eq!(truncate_label("مرحبا بالعالم", 6), "مرحبا…");
        assert_eq!(
            truncate_label("crates/app/src/chart/view.rs", 16),
            "crates/a…view.rs"
        );
        assert_eq!(truncate_label("abc", 0), "");
    }
}

//! Keyboard reading of a chart: arrows step through categories, Escape leaves, and the
//! selected category is read out as text.

use super::number::format_value_with_unit;
use super::spec::ChartSpec;

/// The category selected after pressing `key` with `current` selected among `count`;
/// `None` for a key the chart does not handle.
pub(crate) fn step(key: &str, current: Option<usize>, count: usize) -> Option<Option<usize>> {
    if count == 0 {
        return None;
    }
    match key {
        "right" | "down" => Some(Some(current.map_or(0, |ix| (ix + 1) % count))),
        "left" | "up" => Some(Some(
            current.map_or(count - 1, |ix| (ix + count - 1) % count),
        )),
        "home" => Some(Some(0)),
        "end" => Some(Some(count - 1)),
        "escape" => Some(None),
        _ => None,
    }
}

/// The selected category and its values, as one line: `Cold · Before 8.4 s · After 3.1 s`.
pub(crate) fn readout(spec: &ChartSpec, index: usize) -> Option<String> {
    let label = spec.labels.get(index)?;
    let unit = spec.unit.as_deref();
    let several = spec.series.len() > 1;
    let values = spec.series.iter().map(|series| {
        let value = format_value_with_unit(series.values.get(index).copied().unwrap_or(0.0), unit);
        if several {
            format!("{} {value}", series.name)
        } else {
            value
        }
    });
    Some(
        std::iter::once(label.clone())
            .chain(values)
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse::parse;

    #[test]
    fn arrows_wrap_and_escape_clears() {
        assert_eq!(step("right", None, 3), Some(Some(0)));
        assert_eq!(step("right", Some(2), 3), Some(Some(0)));
        assert_eq!(step("left", None, 3), Some(Some(2)));
        assert_eq!(step("left", Some(0), 3), Some(Some(2)));
        assert_eq!(step("end", None, 3), Some(Some(2)));
        assert_eq!(step("escape", Some(1), 3), Some(None));
        assert_eq!(step("a", Some(1), 3), None);
        assert_eq!(step("right", None, 0), None);
    }

    #[test]
    fn reads_out_the_selected_category() {
        let spec = parse(r#"{"kind":"bar","unit":"s","labels":["Cold"],"series":[{"name":"Before","values":[8.4]},{"name":"After","values":[3.1]}]}"#).expect("bar");
        assert_eq!(
            readout(&spec, 0).as_deref(),
            Some("Cold · Before 8.4 s · After 3.1 s")
        );
        assert_eq!(readout(&spec, 1), None);
    }
}

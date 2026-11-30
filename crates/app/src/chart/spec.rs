//! The validated chart description and the bounds the parser enforces.

use std::fmt;

/// Maximum UTF-8 byte length of a `chart` fence body (16 KiB).
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024;
/// Maximum number of series in one chart.
pub(crate) const MAX_SERIES: usize = 12;
/// Maximum number of data points per series in a line or area chart.
pub(crate) const MAX_POINTS: usize = 200;
/// Maximum number of categories (bars) per series in a bar chart.
pub(crate) const MAX_BARS: usize = 40;
/// Maximum number of slices in a pie or donut chart.
pub(crate) const MAX_SLICES: usize = 12;
/// Maximum number of tiles in a stat row.
pub(crate) const MAX_TILES: usize = 12;

/// A validated chart description ready for layout and rendering.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChartSpec {
    pub(crate) kind: ChartKind,
    pub(crate) title: Option<String>,
    pub(crate) subtitle: Option<String>,
    pub(crate) unit: Option<String>,
    pub(crate) x_title: Option<String>,
    pub(crate) y_title: Option<String>,
    pub(crate) horizontal: bool,
    pub(crate) stacked: bool,
    pub(crate) labels: Vec<String>,
    pub(crate) series: Vec<ChartSeries>,
    pub(crate) tiles: Vec<StatTile>,
}

/// Supported chart kinds in this slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ChartKind {
    Bar,
    Line,
    Area,
    Pie,
    Donut,
    Stats,
}

impl ChartKind {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bar" => Some(Self::Bar),
            "line" => Some(Self::Line),
            "area" => Some(Self::Area),
            "pie" => Some(Self::Pie),
            "donut" => Some(Self::Donut),
            "stats" => Some(Self::Stats),
            _ => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Bar => "Bar chart",
            Self::Line => "Line chart",
            Self::Area => "Area chart",
            Self::Pie => "Pie chart",
            Self::Donut => "Donut chart",
            Self::Stats => "Stats",
        }
    }
}

/// One named series of finite numeric values.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChartSeries {
    pub(crate) name: String,
    pub(crate) values: Vec<f64>,
}

/// One headline metric tile in a `stats` row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StatTile {
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) change: Option<String>,
    pub(crate) direction: Option<ChangeDirection>,
    /// Whether the change is good news (`true`), bad news (`false`) or unstated (`None`).
    /// A direction alone never implies a judgement: a falling build time is good.
    pub(crate) good: Option<bool>,
}

/// Direction indicator for a stat tile's change badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeDirection {
    Up,
    Down,
    Flat,
}

impl ChangeDirection {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "flat" | "neutral" => Some(Self::Flat),
            _ => None,
        }
    }
}

/// Reason a `chart` fence could not be drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChartError {
    pub(crate) reason: String,
}

impl ChartError {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl fmt::Display for ChartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

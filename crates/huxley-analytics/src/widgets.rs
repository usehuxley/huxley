//! Widgets (ADR-134): a question (an analytics query over a catalog source
//! or a dataset) and how to show its answer, as a library item shared down
//! the organization tree and placed on dashboards, the home page, client
//! pages and the client portal. The item itself (drafts, versions, tags) is
//! stored like a report block (`huxley_reports::store`); this module is its
//! spec and the checks on it.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::query::{QuerySpec, Scope, compile};
use crate::{AnalyticsError, AnalyticsResult};

/// Sources a widget can show in the client portal: a portal account sees
/// its own company's rows of these, and nothing else (no datasets).
pub const PORTAL_SOURCES: &[&str] = &["tickets", "time_entries", "assets"];

/// Longest code visual template, in bytes.
pub const MAX_TEMPLATE_BYTES: usize = 64 * 1024;

/// How a widget shows its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = WidgetChart)]
pub enum Chart {
    /// One number.
    Number,
    Table,
    Bar,
    Line,
    Area,
    Pie,
    /// An SVG drawn by the widget's own template (the escape hatch).
    Code,
}

impl Chart {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Table => "table",
            Self::Bar => "bar",
            Self::Line => "line",
            Self::Area => "area",
            Self::Pie => "pie",
            Self::Code => "code",
        }
    }
}

/// How numbers are written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum NumberStyle {
    #[default]
    Number,
    /// With a currency code before it.
    Money,
    /// With a % after it (the value is already a percentage).
    Percent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NumberFormat {
    #[serde(default)]
    pub style: NumberStyle,
    /// Decimal places (default: as many as needed, up to two).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub places: Option<u8>,
    /// For money, e.g. `USD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

/// A value from `from` up shows in `color` (the highest threshold reached
/// wins).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Threshold {
    pub from: f64,
    /// `#rrggbb`.
    pub color: String,
}

/// How a widget looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = WidgetVisual)]
pub struct Visual {
    #[serde(rename = "type")]
    pub chart: Chart,
    /// Series colors (`#rrggbb`), in order; the default palette otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<NumberFormat>,
    /// Colors by value: a number's color, a table's measure cells, a bar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thresholds: Vec<Threshold>,
    /// A code visual's template: minijinja that writes one `<svg>` (see
    /// ADR-134 for the elements and attributes it may use).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

impl Visual {
    pub const fn of(chart: Chart) -> Self {
        Self {
            chart,
            colors: Vec::new(),
            format: None,
            thresholds: Vec::new(),
            template: None,
        }
    }
}

/// The size a widget takes when it's placed: grid columns (of 12) and rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = WidgetSize)]
pub struct Size {
    pub w: u8,
    pub h: u8,
}

impl Size {
    /// The default for a chart: a number is small, the rest half the width.
    pub const fn default_for(chart: Chart) -> Self {
        match chart {
            Chart::Number => Self { w: 3, h: 2 },
            _ => Self { w: 6, h: 4 },
        }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
const fn is_false(b: &bool) -> bool {
    !*b
}

/// A widget's spec: its question and how it's shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WidgetSpec {
    /// The question: an analytics query over a source (or `dataset:<key>`).
    pub query: QuerySpec,
    /// Ignore the page's range (e.g. "open now").
    #[serde(default, skip_serializing_if = "is_false")]
    pub fixed_range: bool,
    pub visual: Visual,
    /// Its size when placed (default: by chart).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// It may be shown in the client portal (its source must be one the
    /// portal shows: tickets, time entries or assets).
    #[serde(default, skip_serializing_if = "is_false")]
    pub portal: bool,
}

impl WidgetSpec {
    pub fn size(&self) -> Size {
        self.size.unwrap_or(Size::default_for(self.visual.chart))
    }

    /// The query it runs for `range`: the range on its source's time
    /// field, unless it fixes its own or already filters that field.
    pub fn query_for(&self, range: &str) -> QuerySpec {
        let mut spec = self.query.clone();
        if let Some(source) = crate::catalog::source(&spec.source)
            && !self.fixed_range
            && !spec.filters.iter().any(|f| f.field == source.time_field)
        {
            spec.filters.push(crate::query::Filter {
                field: source.time_field.to_string(),
                op: crate::query::Op::Within,
                value: serde_json::json!(range),
            });
        }
        spec
    }
}

fn bad(at: impl Into<String>, message: impl Into<String>) -> AnalyticsError {
    AnalyticsError::Invalid(at.into(), message.into())
}

/// Whether `s` is a `#rrggbb` color.
pub fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// Checks a widget's spec: its query (datasets' are checked when they run,
/// as their columns live in the database), that the chart suits the query's
/// shape, and its visual's settings. Where it's wrong is a path in the spec,
/// e.g. `query/measures/0/field`. A code visual's template syntax is checked
/// where it renders (`huxley_reports::svgcode`).
///
/// # Errors
/// The first problem, at its path.
pub fn check(spec: &WidgetSpec) -> AnalyticsResult<()> {
    if !crate::catalog::Source::is_dataset(&spec.query.source) {
        compile(&spec.query, &Scope::All).map_err(|e| match e {
            AnalyticsError::Invalid(field, message) => bad(format!("query/{field}"), message),
            other => other,
        })?;
    }
    let v = &spec.visual;
    let (dims, measures) = (spec.query.dimensions.len(), spec.query.measures.len());
    let fits = match v.chart {
        Chart::Number => dims == 0 && measures == 1,
        Chart::Pie => dims == 1 && measures == 1,
        Chart::Bar | Chart::Line | Chart::Area => (1..=2).contains(&dims) && measures >= 1,
        Chart::Table | Chart::Code => true,
    };
    if !fits {
        return Err(bad(
            "visual/type",
            match v.chart {
                Chart::Number => "a number shows one measure, not grouped",
                Chart::Pie => "a pie shows one measure by one grouping",
                _ => "a chart needs one or two groupings and a measure",
            },
        ));
    }
    match (&v.template, v.chart) {
        (None, Chart::Code) => {
            return Err(bad("visual/template", "a code visual needs a template"));
        }
        (Some(_), c) if c != Chart::Code => {
            return Err(bad("visual/template", "only a code visual has a template"));
        }
        (Some(t), _) if t.len() > MAX_TEMPLATE_BYTES => {
            return Err(bad("visual/template", "at most 64 KB"));
        }
        _ => {}
    }
    if v.colors.len() > 12 {
        return Err(bad("visual/colors", "at most 12 colors"));
    }
    for (i, c) in v.colors.iter().enumerate() {
        if !is_color(c) {
            return Err(bad(format!("visual/colors/{i}"), "a #rrggbb color"));
        }
    }
    if v.thresholds.len() > 10 {
        return Err(bad("visual/thresholds", "at most 10 thresholds"));
    }
    for (i, t) in v.thresholds.iter().enumerate() {
        if !t.from.is_finite() {
            return Err(bad(format!("visual/thresholds/{i}/from"), "a number"));
        }
        if !is_color(&t.color) {
            return Err(bad(
                format!("visual/thresholds/{i}/color"),
                "a #rrggbb color",
            ));
        }
    }
    if let Some(f) = &v.format {
        if f.places.is_some_and(|p| p > 6) {
            return Err(bad("visual/format/places", "0 to 6 decimal places"));
        }
        if let Some(c) = &f.currency
            && (c.is_empty() || c.len() > 3 || !c.chars().all(|ch| ch.is_ascii_uppercase()))
        {
            return Err(bad(
                "visual/format/currency",
                "a three-letter currency code, e.g. USD",
            ));
        }
    }
    if let Some(s) = spec.size
        && (!(1..=12).contains(&s.w) || !(1..=12).contains(&s.h))
    {
        return Err(bad("size", "1 to 12 columns wide and 1 to 12 rows high"));
    }
    if spec.portal {
        check_portal(&spec.query.source).map_err(|m| bad("portal", m))?;
    }
    Ok(())
}

/// Whether `source` may be shown in the client portal.
///
/// # Errors
/// Why not.
pub fn check_portal(source: &str) -> Result<(), String> {
    if PORTAL_SOURCES.contains(&source) {
        Ok(())
    } else {
        Err(format!(
            "the client portal shows only {}",
            PORTAL_SOURCES.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn spec(v: serde_json::Value) -> WidgetSpec {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn widgets_are_checked() {
        let open = spec(json!({
            "query": { "source": "tickets", "measures": [{ "fn": "count" }] },
            "fixedRange": true,
            "visual": { "type": "number", "thresholds": [{ "from": 10, "color": "#ef4444" }],
                        "format": { "style": "number", "places": 0 } },
            "portal": true
        }));
        check(&open).unwrap();
        assert_eq!(open.size(), Size { w: 3, h: 2 });

        let mut wrong = open.clone();
        wrong.visual.chart = Chart::Pie;
        assert!(
            matches!(check(&wrong), Err(AnalyticsError::Invalid(at, _)) if at == "visual/type")
        );

        let mut wrong = open.clone();
        wrong.query.source = "invoices".into();
        assert!(matches!(check(&wrong), Err(AnalyticsError::Invalid(at, _)) if at == "portal"));

        let mut wrong = open.clone();
        wrong.visual.colors = vec!["red".into()];
        assert!(
            matches!(check(&wrong), Err(AnalyticsError::Invalid(at, _)) if at == "visual/colors/0")
        );

        let code = spec(json!({
            "query": { "source": "tickets", "measures": [{ "fn": "count" }], "dimensions": [{ "field": "queue" }] },
            "visual": { "type": "code" }
        }));
        assert!(
            matches!(check(&code), Err(AnalyticsError::Invalid(at, _)) if at == "visual/template")
        );

        let bad_field = spec(json!({
            "query": { "source": "tickets", "measures": [{ "fn": "sum", "field": "nope" }] },
            "visual": { "type": "number" }
        }));
        assert!(
            matches!(check(&bad_field), Err(AnalyticsError::Invalid(at, _)) if at.starts_with("query/"))
        );
        assert!(
            serde_json::from_value::<WidgetSpec>(json!({
                "query": { "source": "tickets" }, "visual": { "type": "number" }, "extra": 1
            }))
            .is_err()
        );
    }

    #[test]
    fn the_range_applies_unless_fixed() {
        let w = spec(json!({
            "query": { "source": "tickets", "measures": [{ "fn": "count" }] },
            "visual": { "type": "number" }
        }));
        let q = w.query_for("last_7_days");
        assert_eq!(q.filters.len(), 1);
        assert_eq!(q.filters[0].value, json!("last_7_days"));
        let fixed = WidgetSpec {
            fixed_range: true,
            ..w
        };
        assert_eq!(fixed.query_for("last_7_days").filters, vec![]);
    }
}

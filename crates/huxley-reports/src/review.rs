//! A business review's sections as tables (`title`, `columns`, `rows` of
//! two cells), as the built-in report shows them: one arm per kind of
//! section in the review's snapshot.

use huxley_advisory::reviews::{ActionItem, ActionSide, ActionStatus, BusinessReview};
use serde_json::Value;

/// The review's sections as tables.
#[allow(clippy::too_many_lines)] // one arm per kind of section
pub fn sections(r: &BusinessReview, snapshot: &Value, items: &[ActionItem]) -> Value {
    use huxley_analytics::export::{Cell, Table};
    let s = |v: &Value| match v {
        Value::Null => "—".to_owned(),
        Value::String(x) => x.clone(),
        other => other.to_string(),
    };
    let pct = |v: &Value| {
        v.as_f64()
            .map_or_else(|| "—".to_owned(), |n| format!("{n:.0}%"))
    };
    let two = |rows: Vec<(String, String)>| -> Vec<Vec<Cell>> {
        rows.into_iter()
            .map(|(a, b)| vec![Cell::Text(a), Cell::Text(b)])
            .collect()
    };
    let mut tables = Vec::new();
    for sec in snapshot["sections"].as_array().into_iter().flatten() {
        let title = s(&sec["title"]);
        let d = &sec["data"];
        let (columns, rows): (Vec<&str>, Vec<Vec<Cell>>) = match sec["kind"].as_str().unwrap_or("")
        {
            // Left out when assembled (the assembler couldn't read it).
            _ if d["restricted"].as_bool() == Some(true) => (
                vec!["", ""],
                two(vec![(String::new(), "Not included in this review.".into())]),
            ),
            "summary" => {
                let mut rows = vec![("Summary".to_owned(), r.summary.clone().unwrap_or_default())];
                if let Some(t) = &r.talking_points {
                    rows.push(("Talking points".into(), t.clone()));
                }
                (vec!["", ""], two(rows))
            }
            "text" => (vec!["", ""], two(vec![(String::new(), s(&d["body"]))])),
            "service" => (
                vec!["Measure", "This period"],
                two(vec![
                    ("Tickets opened".into(), s(&d["opened"])),
                    ("Tickets resolved".into(), s(&d["resolved"])),
                    ("SLA targets met".into(), pct(&d["slaMet"])),
                    ("Satisfied (surveys)".into(), pct(&d["satisfied"])),
                ]),
            ),
            "health" => (
                vec!["Measure", "Value"],
                two(vec![
                    ("Health score".into(), s(&d["score"])),
                    ("At the period's start".into(), s(&d["before"])),
                ]),
            ),
            "alignment" => {
                let mut rows = vec![
                    ("Alignment".to_owned(), pct(&d["score"])),
                    ("At the period's start".into(), pct(&d["before"])),
                ];
                for m in d["misaligned"].as_array().into_iter().flatten() {
                    rows.push((
                        format!("Misaligned: {}", s(&m["question"])),
                        s(&m["remedy"]),
                    ));
                }
                (vec!["", ""], two(rows))
            }
            "security" => {
                let mut rows = Vec::new();
                for p in d["programs"].as_array().into_iter().flatten() {
                    for f in p["frameworks"].as_array().into_iter().flatten() {
                        rows.push((
                            format!("{}: {}", s(&p["name"]), s(&f["name"])),
                            format!("{}%", s(&f["score"])),
                        ));
                    }
                }
                rows.push(("Open risks".into(), s(&d["openRisks"])));
                rows.push(("Accepted".into(), s(&d["accepted"])));
                for risk in d["topRisks"].as_array().into_iter().flatten() {
                    rows.push((
                        format!("Risk: {}", s(&risk["title"])),
                        format!("{} ({})", s(&risk["score"]), s(&risk["band"])),
                    ));
                }
                (vec!["", ""], two(rows))
            }
            "roadmap" => {
                let mut rows: Vec<(String, String)> = d["initiatives"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| {
                        (
                            s(&i["title"]),
                            format!(
                                "{} to {} · {}",
                                s(&i["start"]),
                                s(&i["end"]),
                                s(&i["status"])
                            ),
                        )
                    })
                    .collect();
                rows.push((
                    "Budget, next 12 months".into(),
                    format!(
                        "{} {} minimum, {} recommended",
                        s(&d["budget"]["currency"]),
                        s(&d["budget"]["minimum"]),
                        s(&d["budget"]["recommended"])
                    ),
                ));
                (vec!["Initiative", "When"], two(rows))
            }
            "recommendations" => (
                vec!["Recommendation", "Cost"],
                two(d["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| {
                        (
                            s(&i["title"]),
                            format!(
                                "{} {} one-time, {}/mo",
                                s(&i["currency"]),
                                s(&i["oneTimeCost"]),
                                s(&i["recurringCost"])
                            ),
                        )
                    })
                    .collect()),
            ),
            "actions" => (
                vec!["Action", "Who"],
                two(items
                    .iter()
                    .filter(|i| i.status == ActionStatus::Open)
                    .map(|i| {
                        (
                            i.title.clone(),
                            format!(
                                "{}{}{}",
                                if i.side == ActionSide::Msp {
                                    "Us"
                                } else {
                                    "You"
                                },
                                i.owner_name
                                    .as_ref()
                                    .map(|n| format!(" ({n})"))
                                    .unwrap_or_default(),
                                i.due_on.map(|d| format!(", by {d}")).unwrap_or_default()
                            ),
                        )
                    })
                    .collect()),
            ),
            _ => continue,
        };
        tables.push(Table {
            title,
            columns: columns.into_iter().map(String::from).collect(),
            rows,
            note: None,
        });
    }
    let text = |c: &Cell| match c {
        Cell::Text(s) | Cell::Number(s) => s.clone(),
        Cell::Empty => String::new(),
    };
    Value::Array(
        tables
            .iter()
            .map(|t| {
                serde_json::json!({
                    "title": t.title,
                    "columns": t.columns,
                    "rows": t.rows.iter().map(|r| r.iter().map(text).collect::<Vec<_>>()).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

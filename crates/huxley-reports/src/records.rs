//! What a report sees as `record` for each record kind (ADR-133), and
//! loading a record by id (in the connection's scope: callers read it as
//! whoever renders it, or check who may see it first).
//! The API's PDF routes and the workflow step share these.

use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::RecordKind;

/// A record to render: where it belongs and what the template sees as
/// `record`, with the file name and title to use.
#[derive(Debug, Clone)]
pub struct RecordData {
    pub org_id: Uuid,
    pub record: Json,
    pub file_name: String,
    pub title: String,
}

/// An invoice (or credit memo), as the API returns it.
pub fn invoice(i: &huxley_billing::invoices::Invoice) -> RecordData {
    let what = if i.kind == "credit_memo" {
        "Credit memo"
    } else {
        "Invoice"
    };
    RecordData {
        org_id: i.org_id,
        record: serde_json::to_value(i).unwrap_or_default(),
        file_name: format!("INV-{}.pdf", i.number),
        title: format!("{what} INV-{}", i.number),
    }
}

/// A quote without its costs and margin (its PDF goes to the client), with
/// its lines grouped under their headings (`sections`: `title`, `lines`)
/// and its optional lines (`options`).
pub fn quote(q: &huxley_sales::quotes::Quote) -> RecordData {
    use huxley_sales::quotes::LineKind;
    let mut record = serde_json::to_value(q).unwrap_or_default();
    if let Some(lines) = record.get_mut("lines").and_then(Json::as_array_mut) {
        for line in lines {
            if let Some(m) = line.as_object_mut() {
                m.remove("unitCost");
            }
        }
    }
    if let Some(t) = record.get_mut("totals").and_then(Json::as_object_mut) {
        t.remove("firstYearCost");
        t.remove("marginPct");
    }
    let lines = record["lines"].as_array().cloned().unwrap_or_default();
    let mut sections: Vec<Json> = Vec::new();
    let mut current = json!({ "title": "Quote", "lines": [] });
    let mut options = Vec::new();
    for (l, line) in q.lines.iter().zip(lines) {
        if l.kind == LineKind::Heading {
            if current["lines"].as_array().is_some_and(|a| !a.is_empty()) {
                sections.push(current);
            }
            current = json!({ "title": l.name, "lines": [] });
        } else if l.optional {
            options.push(line);
        } else if let Some(a) = current["lines"].as_array_mut() {
            a.push(line);
        }
    }
    if current["lines"].as_array().is_some_and(|a| !a.is_empty()) {
        sections.push(current);
    }
    record["sections"] = Json::Array(sections);
    record["options"] = Json::Array(options);
    RecordData {
        org_id: q.org_id,
        record,
        file_name: format!("Q-{}-r{}.pdf", q.number, q.revision),
        title: format!("Quote Q-{}: {}", q.number, q.title),
    }
}

/// A purchase order, as the API returns it.
pub fn purchase_order(o: &huxley_inventory::orders::Order) -> RecordData {
    RecordData {
        org_id: o.org_id,
        record: serde_json::to_value(o).unwrap_or_default(),
        file_name: format!("PO-{}.pdf", o.number),
        title: format!("Purchase order PO-{}", o.number),
    }
}

/// A ticket with its public updates as `comments` (`authorName`,
/// `createdAt`, `body`).
pub fn ticket(
    t: &huxley_servicedesk::tickets::Ticket,
    notes: &[huxley_servicedesk::tickets::Note],
) -> RecordData {
    let mut record = serde_json::to_value(t).unwrap_or_default();
    record["comments"] = Json::Array(
        notes
            .iter()
            .filter(|n| n.kind != "internal")
            .map(|n| {
                json!({
                    "kind": n.kind,
                    "authorName": n.author_name.clone().or_else(|| n.author_contact_name.clone()),
                    "createdAt": n.created_at
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default(),
                    "body": n.body,
                })
            })
            .collect(),
    );
    RecordData {
        org_id: t.org_id,
        file_name: format!("{}.pdf", t.reference),
        title: format!("{}: {}", t.reference, t.title),
        record,
    }
}

/// An agreement (ADR-136), with `kindLabel` and `facts`: its term,
/// renewal and coverage as label and value pairs.
pub fn agreement(a: &huxley_contracts::agreements::Agreement) -> RecordData {
    use huxley_contracts::agreements::AgreementKind;
    let mut record = serde_json::to_value(a).unwrap_or_default();
    let kind = match a.kind {
        AgreementKind::Managed => "Managed services",
        AgreementKind::BlockHours => "Block hours",
        AgreementKind::TimeMaterials => "Time and materials",
        AgreementKind::Project => "Project",
    };
    let hours = |m: i32| {
        let h = f64::from(m) / 60.0;
        if h.fract() == 0.0 {
            format!("{h:.0}")
        } else {
            format!("{h:.1}")
        }
    };
    let mut facts = vec![
        json!(["Starts", a.starts_on.to_string()]),
        json!([
            "Ends",
            a.ends_on
                .map_or_else(|| "No end date".to_owned(), |d| d.to_string())
        ]),
    ];
    if a.ends_on.is_some() {
        facts.push(json!([
            "Renewal",
            if a.auto_renew {
                format!(
                    "Renews automatically unless notice is given {} days before it ends",
                    a.renewal_notice_days
                )
            } else {
                "Doesn't renew automatically".to_owned()
            }
        ]));
    }
    if let Some(m) = a.monthly_minutes {
        facts.push(json!(["Included", format!("{} hours a month", hours(m))]));
    }
    if let Some(m) = a.block_minutes {
        facts.push(json!(["Hours bought", hours(m)]));
    }
    if let Some(sla) = &a.sla_policy_name {
        facts.push(json!(["Service levels", sla]));
    }
    record["kindLabel"] = json!(kind);
    record["facts"] = json!(facts);
    RecordData {
        org_id: a.org_id,
        file_name: format!("{}.pdf", a.name),
        title: a.name.clone(),
        record,
    }
}

/// A business review with its snapshot and action items (those agreed in
/// it and those still open from before), and `sections`: each section as a
/// table (`title`, `columns`, `rows` of two cells), as the built-in report
/// shows them.
pub fn business_review(
    review: &huxley_advisory::reviews::BusinessReview,
    snapshot: &Json,
    items: &[huxley_advisory::reviews::ActionItem],
) -> RecordData {
    let mut record = serde_json::to_value(review).unwrap_or_default();
    record["snapshot"] = snapshot.clone();
    record["actionItems"] = serde_json::to_value(items).unwrap_or_default();
    record["sections"] = crate::review::sections(review, snapshot, items);
    RecordData {
        org_id: review.org_id,
        record,
        file_name: format!("business-review-{}.pdf", review.id),
        title: format!("{}: {}", review.org_name, review.title),
    }
}

/// A review's action items as its page shows them: agreed in it, and
/// those of its organization still open.
pub async fn review_items(
    conn: &mut PgConnection,
    review: &huxley_advisory::reviews::BusinessReview,
) -> Result<Vec<huxley_advisory::reviews::ActionItem>, String> {
    use huxley_advisory::reviews::{self, ActionFilter};
    let mut items = reviews::actions(
        &mut *conn,
        &ActionFilter {
            review_id: Some(review.id),
            ..Default::default()
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    for open in reviews::actions(
        &mut *conn,
        &ActionFilter {
            org_id: Some(review.org_id),
            open: true,
            ..Default::default()
        },
    )
    .await
    .map_err(|e| e.to_string())?
    {
        if !items.iter().any(|i| i.id == open.id) {
            items.push(open);
        }
    }
    Ok(items)
}

/// Loads record `id` of `kind` in the connection's scope (none: not found
/// there).
pub async fn load(
    conn: &mut PgConnection,
    kind: RecordKind,
    id: Uuid,
) -> Result<Option<RecordData>, String> {
    let gone = |e: &dyn std::fmt::Display| e.to_string().to_lowercase().contains("not found");
    Ok(match kind {
        RecordKind::Invoice => match huxley_billing::invoices::get(conn, id).await {
            Ok(i) => Some(invoice(&i)),
            Err(e) if gone(&e) => None,
            Err(e) => return Err(e.to_string()),
        },
        RecordKind::Quote => match huxley_sales::quotes::get(conn, id).await {
            Ok(q) => Some(quote(&q)),
            Err(e) if gone(&e) => None,
            Err(e) => return Err(e.to_string()),
        },
        RecordKind::PurchaseOrder => match huxley_inventory::orders::get(conn, id).await {
            Ok(o) => Some(purchase_order(&o)),
            Err(e) if gone(&e) => None,
            Err(e) => return Err(e.to_string()),
        },
        RecordKind::BusinessReview => match huxley_advisory::reviews::get(&mut *conn, id).await {
            Ok(r) => {
                let snapshot = huxley_advisory::reviews::snapshot(&mut *conn, id)
                    .await
                    .map_err(|e| e.to_string())?;
                let items = review_items(conn, &r).await?;
                Some(business_review(&r, &snapshot, &items))
            }
            Err(e) if gone(&e) => None,
            Err(e) => return Err(e.to_string()),
        },
        RecordKind::Agreement => match huxley_contracts::agreements::get(&mut *conn, id).await {
            Ok(a) => Some(agreement(&a)),
            Err(e) if gone(&e) => None,
            Err(e) => return Err(e.to_string()),
        },
        RecordKind::Ticket => match huxley_servicedesk::tickets::get(&mut *conn, id).await {
            Ok(t) => {
                let notes = huxley_servicedesk::tickets::notes(conn, id)
                    .await
                    .map_err(|e| e.to_string())?;
                Some(ticket(&t, &notes))
            }
            Err(e) if gone(&e) => None,
            Err(e) => return Err(e.to_string()),
        },
    })
}

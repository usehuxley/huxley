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
    // Its PDF goes to the client: without the lines' costs (sc-281).
    if let Some(lines) = record.get_mut("lines").and_then(Json::as_array_mut) {
        for line in lines {
            if let Some(m) = line.as_object_mut() {
                m.remove("unitCost");
            }
        }
    }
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

/// A policy (ADR-136) at `version` (its published one, else its latest):
/// `version`, `versionStatus`, `publishedOn`, `facts` (owner, category,
/// controls, next review as label and value pairs) and `paragraphs`, its
/// Markdown text as blocks (`kind`: `heading`, `subheading`, `text`,
/// `item`, `code` or `rule`; `text`; for items `marker` and `depth`).
pub fn policy(
    p: &huxley_grc::policies::Policy,
    version: Option<&huxley_grc::policies::PolicyVersion>,
) -> RecordData {
    let mut record = serde_json::to_value(p).unwrap_or_default();
    let mut facts = Vec::new();
    if let Some(owner) = &p.owner_name {
        facts.push(json!(["Owner", owner]));
    }
    if let Some(category) = p.category.as_deref().filter(|c| !c.trim().is_empty()) {
        facts.push(json!(["Category", category]));
    }
    if !p.controls.is_empty() {
        let refs: Vec<String> = p
            .controls
            .iter()
            .map(|c| format!("{} {}", c.reference, c.name))
            .collect();
        facts.push(json!(["Supports", refs.join("; ")]));
    }
    if let Some(next) = p.next_review_on {
        facts.push(json!(["Next review", next.to_string()]));
    }
    record["facts"] = json!(facts);
    if let Some(v) = version {
        record["version"] = json!(v.version);
        record["versionStatus"] = serde_json::to_value(v.status).unwrap_or_default();
        record["publishedOn"] = json!(v.published_at.map(|t| t.date().to_string()));
        record["paragraphs"] = Json::Array(markdown_paragraphs(&v.body));
    } else {
        record["paragraphs"] = json!([]);
    }
    let v = version.map(|v| v.version);
    RecordData {
        org_id: p.org_id,
        file_name: match v {
            Some(v) => format!("{} v{v}.pdf", p.title),
            None => format!("{}.pdf", p.title),
        },
        title: p.title.clone(),
        record,
    }
}

/// Markdown as plain blocks a report can lay out: headings, paragraphs,
/// list items (with their marker and depth), code and rules. Inline
/// formatting is dropped; links keep their text.
#[allow(clippy::too_many_lines)] // one pass over the Markdown events
pub fn markdown_paragraphs(markdown: &str) -> Vec<Json> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut out = Vec::new();
    let mut text = String::new();
    // Each open list: the next number, or none for bullets.
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut marker: Option<String> = None;
    let mut heading: Option<u8> = None;
    let mut code = false;
    let mut cells: Vec<String> = Vec::new();
    let flush = |out: &mut Vec<Json>,
                 text: &mut String,
                 heading: Option<u8>,
                 marker: &mut Option<String>,
                 depth: usize,
                 code: bool| {
        let t = if code {
            text.trim_end().to_owned()
        } else {
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        text.clear();
        if t.is_empty() && marker.is_none() {
            return;
        }
        let kind = match heading {
            Some(1 | 2) => "heading",
            Some(_) => "subheading",
            None if code => "code",
            None if marker.is_some() => "item",
            None => "text",
        };
        let mut block = json!({ "kind": kind, "text": t });
        if kind == "item" {
            block["marker"] = json!(marker.take().unwrap_or_default());
            block["depth"] = json!(depth.saturating_sub(1));
        }
        out.push(block);
    };
    for event in Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    ) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
                heading = Some(level as u8);
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(
                    &mut out,
                    &mut text,
                    heading,
                    &mut marker,
                    lists.len(),
                    false,
                );
                heading = None;
            }
            Event::Start(Tag::List(first)) => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
                lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
                let nested = lists.len() > 1;
                marker = Some(match lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}.");
                        *n += 1;
                        m
                    }
                    _ if nested => "–".to_owned(),
                    _ => "•".to_owned(),
                });
            }
            Event::End(TagEnd::Item | TagEnd::Paragraph | TagEnd::BlockQuote(_)) => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
                code = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), true);
                code = false;
            }
            Event::Start(Tag::TableRow | Tag::TableHead) => cells.clear(),
            Event::End(TagEnd::TableCell) => {
                cells.push(text.split_whitespace().collect::<Vec<_>>().join(" "));
                text.clear();
            }
            Event::End(TagEnd::TableRow | TagEnd::TableHead) => {
                text = cells.join(" · ");
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
                cells.clear();
            }
            Event::Text(t) | Event::Code(t) => text.push_str(&t),
            Event::SoftBreak => text.push(' '),
            Event::HardBreak => text.push(if code { '\n' } else { ' ' }),
            Event::Rule => {
                flush(&mut out, &mut text, None, &mut marker, lists.len(), false);
                out.push(json!({ "kind": "rule", "text": "" }));
            }
            _ => {}
        }
    }
    flush(&mut out, &mut text, None, &mut marker, lists.len(), code);
    out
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

/// The version a policy's PDF shows: the published one, else the latest.
pub fn policy_version<'a>(
    p: &huxley_grc::policies::Policy,
    versions: &'a [huxley_grc::policies::PolicyVersion],
) -> Option<&'a huxley_grc::policies::PolicyVersion> {
    p.published_version
        .and_then(|n| versions.iter().find(|v| v.version == n))
        .or_else(|| versions.first())
}

/// A made-up client for previewing a record report without a real record:
/// what the template sees as `org` with [`sample`]'s record.
pub fn sample_org() -> Json {
    json!({
        "id": Uuid::nil(),
        "name": "Northwind Traders",
        "address": "12 Harbour Street\nSuite 4\nPortland, OR, 97205\nUS",
        "addressLines": ["12 Harbour Street", "Suite 4", "Portland, OR, 97205", "US"],
        "phone": "+1 503 555 0142",
        "website": "https://northwind.example",
    })
}

fn day(y: i32, m: time::Month, d: u8) -> Option<time::Date> {
    time::Date::from_calendar_date(y, m, d).ok()
}

fn at(date: Option<time::Date>) -> time::OffsetDateTime {
    date.unwrap_or(time::Date::MIN).with_hms(9, 0, 0).map_or(
        time::OffsetDateTime::UNIX_EPOCH,
        time::PrimitiveDateTime::assume_utc,
    )
}

/// A made-up record of `kind` for the designer's preview and its list of
/// fields: built from the real types (and the same functions that turn a
/// real one into what a template sees), so it has every field a real one
/// has.
#[allow(clippy::too_many_lines)] // one record each, field by field
pub fn sample(kind: RecordKind) -> Option<RecordData> {
    use rust_decimal::Decimal;
    use time::Month::{December, January, November};
    let d = |n: i64, scale: u32| Decimal::new(n, scale);
    match kind {
        RecordKind::Invoice => {
            use huxley_billing::invoices::{Invoice, Line, LineKind, Status};
            let line =
                |kind, description: &str, quantity: Decimal, unit: &str, price: Decimal| Line {
                    id: Uuid::nil(),
                    kind,
                    description: description.to_owned(),
                    quantity,
                    unit: unit.to_owned(),
                    unit_price: price,
                    amount: (quantity * price).round_dp(2),
                    product_id: None,
                    tax_code: None,
                    edited: false,
                    sources: 1,
                };
            let lines = vec![
                line(
                    LineKind::Recurring,
                    "Managed services, November",
                    d(25, 0),
                    "seat",
                    d(45, 0),
                ),
                line(
                    LineKind::Time,
                    "Remote support",
                    d(35, 1),
                    "hour",
                    d(150, 0),
                ),
                line(
                    LineKind::Product,
                    "Firewall licence (1 year)",
                    d(1, 0),
                    "each",
                    d(320, 0),
                ),
            ];
            let issued = day(2026, December, 1);
            Some(invoice(&Invoice {
                id: Uuid::nil(),
                org_id: Uuid::nil(),
                org_name: "Northwind Traders".into(),
                number: 1001,
                kind: "invoice".into(),
                credit_of: None,
                status: Status::Approved,
                on_hold: false,
                hold_reason: None,
                currency: "USD".into(),
                period_start: day(2026, November, 1),
                period_end: day(2026, November, 30),
                issued_on: issued,
                due_on: day(2026, December, 31),
                notes: Some("Thank you for your business.".into()),
                run_id: None,
                approved_by_name: Some("Sam Lee".into()),
                approved_at: Some(at(issued)),
                total: lines.iter().map(|l| l.amount).sum(),
                review_status: huxley_billing::review::ReviewStatus::NotNeeded,
                version: 1,
                created_at: at(issued),
                lines,
            }))
        }
        RecordKind::Quote => {
            use huxley_sales::quotes::{Billing, Line, LineKind, Quote, Status};
            let mut position = 0;
            let mut line = |kind,
                            name: &str,
                            billing,
                            quantity: Decimal,
                            unit: &str,
                            price: Decimal,
                            optional| {
                position += 1;
                Line {
                    id: Uuid::nil(),
                    position,
                    kind,
                    product_id: None,
                    sku: (kind == LineKind::Item && unit == "each")
                        .then(|| format!("HW-{position:03}")),
                    name: name.to_owned(),
                    description: String::new(),
                    billing,
                    quantity,
                    unit: unit.to_owned(),
                    unit_cost: Decimal::ZERO,
                    unit_price: price,
                    discount_pct: Decimal::ZERO,
                    taxable: true,
                    optional,
                    selected: false,
                    total: (quantity * price).round_dp(2),
                }
            };
            let zero = Decimal::ZERO;
            let lines = vec![
                line(
                    LineKind::Heading,
                    "Hardware",
                    Billing::OneTime,
                    zero,
                    "",
                    zero,
                    false,
                ),
                line(
                    LineKind::Item,
                    "24-port switch",
                    Billing::OneTime,
                    d(2, 0),
                    "each",
                    d(1200, 0),
                    false,
                ),
                line(
                    LineKind::Item,
                    "Wi-Fi access point",
                    Billing::OneTime,
                    d(6, 0),
                    "each",
                    d(280, 0),
                    false,
                ),
                line(
                    LineKind::Heading,
                    "Services",
                    Billing::OneTime,
                    zero,
                    "",
                    zero,
                    false,
                ),
                line(
                    LineKind::Item,
                    "Installation",
                    Billing::OneTime,
                    d(8, 0),
                    "hour",
                    d(150, 0),
                    false,
                ),
                line(
                    LineKind::Item,
                    "Managed network",
                    Billing::Monthly,
                    d(1, 0),
                    "month",
                    d(300, 0),
                    false,
                ),
                line(
                    LineKind::Item,
                    "Spare switch",
                    Billing::OneTime,
                    d(1, 0),
                    "each",
                    d(1200, 0),
                    true,
                ),
            ];
            let created = day(2026, December, 1);
            Some(quote(&Quote {
                id: Uuid::nil(),
                org_id: Uuid::nil(),
                org_name: "Northwind Traders".into(),
                number: 1001,
                opportunity_id: None,
                opportunity_name: Some("Office network refresh".into()),
                title: "Office network refresh".into(),
                status: Status::Sent,
                revision: 1,
                currency: "USD".into(),
                valid_until: day(2027, January, 31),
                contact_id: None,
                contact_name: Some("Dana Reyes".into()),
                contact_email: Some("dana@northwind.example".into()),
                owner_id: None,
                owner_name: Some("Sam Lee".into()),
                intro: "Thanks for the chance to quote. This replaces the office switches and Wi-Fi.".into(),
                terms: "Prices exclude tax. Payment is due within 30 days of acceptance.".into(),
                sent_at: Some(at(created)),
                decided_at: None,
                decided_by: None,
                decline_reason: None,
                review_status: huxley_sales::review::ReviewStatus::NotNeeded,
                sales_order_id: None,
                version: 1,
                created_at: at(created),
                updated_at: at(created),
                totals: huxley_sales::quotes::totals(&lines),
                lines,
                scope_version_id: None,
                scope: Some(huxley_sales::scoping::ScopeOfWork {
                    version_id: Uuid::nil(),
                    number: 1,
                    sections: vec![
                        huxley_sales::scoping::SowSection {
                            title: "What we'll do".into(),
                            body: "Replace the two office switches and six access points, and set up monitoring.".into(),
                        },
                        huxley_sales::scoping::SowSection {
                            title: "Not included".into(),
                            body: "New cabling.".into(),
                        },
                    ],
                }),
            }))
        }
        RecordKind::PurchaseOrder => Some(sample_purchase_order()),
        RecordKind::Ticket => Some(sample_ticket()),
        RecordKind::Agreement => Some(sample_agreement()),
        RecordKind::Policy => Some(sample_policy()),
        RecordKind::BusinessReview => Some(sample_business_review()),
    }
}

fn sample_purchase_order() -> RecordData {
    use huxley_inventory::orders::{Line, Order, Status};
    use rust_decimal::Decimal;
    use time::Month::December;
    let line = |sku: &str, name: &str, quantity: i64, cost: i64| {
        let quantity = Decimal::new(quantity, 0);
        let unit_cost = Decimal::new(cost, 2);
        Line {
            id: Uuid::nil(),
            item_id: None,
            tracking: None,
            sku: Some(sku.to_owned()),
            name: name.to_owned(),
            quantity,
            unit_cost,
            total: (quantity * unit_cost).round_dp(2),
            received: Decimal::ZERO,
            for_ref_type: None,
            for_ref_id: None,
            for_ref_name: Some("T-1042: New starter laptop".into()),
        }
    };
    let lines = vec![
        line("NB-14-G5", "14\" business laptop", 2, 109_900),
        line("DK-USBC", "USB-C dock", 2, 18_950),
        line("CBL-C2", "USB-C cable, 2 m", 4, 1_299),
    ];
    let made = day(2026, December, 1);
    purchase_order(&Order {
        id: Uuid::nil(),
        org_id: Uuid::nil(),
        number: 1001,
        vendor_id: Uuid::nil(),
        vendor_name: "Contoso Distribution".into(),
        vendor_email: Some("orders@contoso.example".into()),
        status: Status::Ordered,
        currency: "USD".into(),
        expected_on: day(2026, December, 8),
        ship_to: None,
        ship_to_name: Some("Head office".into()),
        vendor_reference: Some("SO-88213".into()),
        notes: Some("Deliver to reception, 9 to 5.".into()),
        rejection: None,
        created_by_name: Some("Sam Lee".into()),
        submitted_at: Some(at(made)),
        approved_by_name: Some("Alex Kim".into()),
        approved_at: Some(at(made)),
        ordered_at: Some(at(made)),
        closed_at: None,
        total: lines.iter().map(|l| l.total).sum(),
        version: 1,
        created_at: at(made),
        updated_at: at(made),
        lines,
    })
}

fn sample_ticket() -> RecordData {
    use huxley_servicedesk::tickets::{Note, Ticket};
    use time::Month::December;
    let opened = at(day(2026, December, 1));
    let hours = |h: i64| opened + time::Duration::hours(h);
    let note = |kind: &str, author: &str, body: &str, after: i64| Note {
        id: Uuid::nil(),
        kind: kind.to_owned(),
        body: body.to_owned(),
        author_user_id: None,
        author_name: Some(author.to_owned()),
        author_contact_id: None,
        author_contact_name: None,
        author_email: None,
        email_id: None,
        emailed_to: None,
        emailed_at: None,
        email_error: None,
        created_at: hours(after),
    };
    let notes = [
        note(
            "public",
            "Sam Lee",
            "Thanks Dana, I've reset the printer's queue. Can you try printing again?",
            1,
        ),
        note("internal", "Sam Lee", "Driver was out of date.", 2),
        note(
            "resolution",
            "Sam Lee",
            "Updated the printer driver on the office PCs. Printing works again.",
            3,
        ),
    ];
    ticket(
        &Ticket {
            id: Uuid::nil(),
            reference: "T-1042".into(),
            number: 1042,
            org_id: Uuid::nil(),
            org_name: "Northwind Traders".into(),
            type_key: "incident".into(),
            type_name: "Incident".into(),
            status_key: "resolved".into(),
            status_name: "Resolved".into(),
            status_category: "resolved".into(),
            title: "Office printer won't print".into(),
            description: "Since this morning nothing prints on the second floor printer.".into(),
            impact: 2,
            urgency: 2,
            priority: "p3".into(),
            priority_overridden: false,
            queue_id: None,
            queue_name: Some("Service Desk".into()),
            requester_id: None,
            requester_name: Some("Dana Reyes".into()),
            requester_email: Some("dana@northwind.example".into()),
            assignee_user_id: None,
            assignee_user_name: Some("Sam Lee".into()),
            assignee_team_id: None,
            assignee_team_name: Some("Tier 1".into()),
            source: "email".into(),
            custom_fields: json!({}),
            version: 1,
            created_at: opened,
            updated_at: hours(3),
            first_response_at: Some(hours(1)),
            resolved_at: Some(hours(3)),
            closed_at: None,
            sla_policy: Some("Standard".into()),
            response_due_at: Some(hours(2)),
            response_met: Some(true),
            response_breached_at: None,
            resolution_due_at: Some(hours(8)),
            resolution_met: Some(true),
            resolution_breached_at: None,
            sla_paused: false,
            merged_into_id: None,
            merged_into_reference: None,
            tier_id: None,
            tier_name: Some("Tier 1".into()),
            project_id: None,
            project_name: None,
        },
        &notes,
    )
}

fn sample_agreement() -> RecordData {
    use huxley_contracts::agreements::{
        Agreement, AgreementKind, AgreementStatus, Line, LineBilling, Rate,
    };
    use rust_decimal::Decimal;
    use time::Month::{December, January};
    let made = at(day(2026, December, 1));
    agreement(&Agreement {
        id: Uuid::nil(),
        org_id: Uuid::nil(),
        org_name: "Northwind Traders".into(),
        name: "Managed services 2027".into(),
        kind: AgreementKind::Managed,
        status: AgreementStatus::Active,
        starts_on: day(2027, January, 1).unwrap_or(time::Date::MIN),
        ends_on: day(2027, December, 31),
        auto_renew: true,
        renewal_notice_days: 60,
        currency: "USD".into(),
        priority: 0,
        covers_all_work_types: true,
        work_type_ids: Vec::new(),
        asset_type_ids: Vec::new(),
        monthly_minutes: Some(600),
        block_minutes: None,
        billing_increment: 15,
        sla_policy_id: None,
        sla_policy_name: Some("Standard".into()),
        notes: "Covers the office and remote staff.".into(),
        version: 1,
        created_at: made,
        updated_at: made,
        rates: vec![Rate {
            agreement_id: Uuid::nil(),
            work_type_id: None,
            work_type_name: Some("After hours".into()),
            hourly_rate: Decimal::new(225, 0),
        }],
        lines: vec![Line {
            id: Uuid::nil(),
            agreement_id: Uuid::nil(),
            product_id: None,
            product_sku: Some("MS-SEAT".into()),
            description: "Managed services, per seat".into(),
            quantity: Decimal::new(25, 0),
            unit_price: Some(Decimal::new(45, 0)),
            effective_price: Some(Decimal::new(45, 0)),
            billing: LineBilling::Monthly,
            // Agreement PDFs never include line costs.
            unit_cost: None,
        }],
    })
}

fn sample_policy() -> RecordData {
    use huxley_grc::policies::{ControlRef, Policy, PolicyVersion, Status, VersionStatus};
    use time::Month::{December, June};
    let published = at(day(2026, December, 1));
    let body = "# Acceptable use\n\nThis policy says how staff may use company devices and accounts.\n\n## Rules\n\n1. Lock your screen when you leave it.\n2. Don't share passwords; use the password manager.\n3. Report a lost device the same day.\n";
    let version = PolicyVersion {
        version: 2,
        body: body.into(),
        html: String::new(),
        changes: Some("Added the lost device rule.".into()),
        status: VersionStatus::Published,
        approved_by_name: Some("Alex Kim".into()),
        approved_at: Some(published),
        published_at: Some(published),
        created_by_name: Some("Sam Lee".into()),
        created_at: published,
    };
    policy(
        &Policy {
            id: Uuid::nil(),
            org_id: Uuid::nil(),
            org_name: "Northwind Traders".into(),
            program_id: None,
            program_name: Some("Security program".into()),
            title: "Acceptable Use Policy".into(),
            category: Some("People".into()),
            owner_id: None,
            owner_name: Some("Alex Kim".into()),
            status: Status::Published,
            published_version: Some(2),
            latest_version: 2,
            latest_status: VersionStatus::Published,
            review_interval_days: 365,
            next_review_on: day(2027, June, 1),
            review_due: false,
            attestations_requested: 25,
            attestations_done: 21,
            controls: vec![ControlRef {
                id: Uuid::nil(),
                reference: "A.5.10".into(),
                name: "Acceptable use of information".into(),
            }],
        },
        Some(&version),
    )
}

fn sample_business_review() -> RecordData {
    use huxley_advisory::reviews::{
        ActionItem, ActionSide, ActionStatus, Audience, BusinessReview, Status,
    };
    use time::Month::{December, January, October};
    let review = BusinessReview {
        id: Uuid::nil(),
        org_id: Uuid::nil(),
        org_name: "Northwind Traders".into(),
        template_id: Uuid::nil(),
        template_name: "Quarterly business review".into(),
        audience: Audience::Qbr,
        title: "Q4 2026 review".into(),
        period_start: day(2026, October, 1).unwrap_or(time::Date::MIN),
        period_end: day(2026, December, 31).unwrap_or(time::Date::MIN),
        status: Status::Ready,
        owner_id: None,
        owner_name: Some("Sam Lee".into()),
        due_on: day(2027, January, 15),
        meeting_at: Some(at(day(2027, January, 12))),
        location: Some("Northwind office".into()),
        summary: Some("A steady quarter: fewer tickets, all SLA targets met.".into()),
        talking_points: Some("The laptop refresh, and moving the file server to the cloud.".into()),
        notes: None,
        assembled_at: Some(at(day(2027, January, 5))),
        delivered_at: None,
        shared: false,
    };
    let snapshot = json!({ "sections": [
        { "kind": "summary", "title": "Summary", "data": {} },
        { "kind": "service", "title": "Service", "data": { "opened": 42, "resolved": 40, "slaMet": 96, "satisfied": 92 } },
        { "kind": "health", "title": "Health", "data": { "score": 82, "before": 78 } },
        { "kind": "actions", "title": "Action Items", "data": {} },
    ] });
    let item = |title: &str, side, owner: &str, due| ActionItem {
        id: Uuid::nil(),
        org_id: Uuid::nil(),
        review_id: Some(Uuid::nil()),
        review_title: Some("Q4 2026 review".into()),
        title: title.to_owned(),
        side,
        owner_user_id: None,
        owner_contact_id: None,
        owner_name: Some(owner.to_owned()),
        due_on: due,
        overdue: false,
        status: ActionStatus::Open,
    };
    let items = [
        item(
            "Quote the laptop refresh",
            ActionSide::Msp,
            "Sam Lee",
            day(2027, January, 31),
        ),
        item(
            "Pick a date for the file server move",
            ActionSide::Client,
            "Dana Reyes",
            None,
        ),
    ];
    business_review(&review, &snapshot, &items)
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
        RecordKind::Policy => match huxley_grc::policies::get(&mut *conn, id).await {
            Ok(p) => {
                let versions = huxley_grc::policies::versions(&mut *conn, id)
                    .await
                    .map_err(|e| e.to_string())?;
                Some(policy(&p, policy_version(&p, &versions)))
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_becomes_plain_blocks() {
        let blocks = markdown_paragraphs(
            "# Title\n\nSome *soft*\nwrapped `text`.\n\n### Detail\n\n1. First\n2. Second\n   - Inner\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```\nlet x = 1;\n```\n",
        );
        let kinds: Vec<&str> = blocks.iter().map(|b| b["kind"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            [
                "heading",
                "text",
                "subheading",
                "item",
                "item",
                "item",
                "text",
                "text",
                "code"
            ],
            "{blocks:?}"
        );
        assert_eq!(blocks[0]["text"], "Title");
        assert_eq!(blocks[1]["text"], "Some soft wrapped text.");
        assert_eq!(blocks[3]["marker"], "1.");
        assert_eq!(blocks[4]["marker"], "2.");
        assert_eq!(blocks[5]["marker"], "–");
        assert_eq!(blocks[5]["depth"], 1);
        assert_eq!(blocks[6]["text"], "A · B");
        assert_eq!(blocks[7]["text"], "1 · 2");
        assert_eq!(blocks[8]["text"], "let x = 1;");
    }
}

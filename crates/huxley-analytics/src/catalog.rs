//! The sources a query can ask about (ADR-041). Each is a curated view of
//! one kind of record: its `FROM` (always joining the owning organization
//! as `o`), the module and permission that govern it, and its fields.

use std::borrow::Cow;

use serde::Serialize;
use utoipa::ToSchema;

/// Text that's usually written in the catalog, or made for a dataset.
pub type Text = Cow<'static, str>;

/// What a field holds, which decides the operators, measures and time
/// buckets it allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Number,
    Bool,
    /// A calendar date.
    Date,
    /// A moment (timestamptz).
    Time,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AnalyticsField)]
pub struct Field {
    #[schema(value_type = String)]
    pub key: Text,
    #[schema(value_type = String)]
    pub label: Text,
    pub kind: Kind,
    #[serde(skip)]
    pub sql: Text,
    /// A second permission (and module) it needs, beyond its source's:
    /// a field from another module's records, such as a ticket's project.
    /// Callers who don't hold it where they read the source don't get it.
    #[serde(skip)]
    pub requires: Option<Requires>,
}

/// What a field needs beyond its source's permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Requires {
    pub permission: &'static str,
    pub module: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AnalyticsSource)]
pub struct Source {
    #[schema(value_type = String)]
    pub key: Text,
    #[schema(value_type = String)]
    pub label: Text,
    #[schema(value_type = String)]
    pub description: Text,
    /// The module it belongs to, if any.
    pub module: Option<&'static str>,
    /// The permission that reads it.
    pub permission: &'static str,
    /// The time field most queries bucket by.
    #[schema(value_type = String)]
    pub time_field: Text,
    #[schema(value_type = Vec<Field>)]
    pub fields: Cow<'static, [Field]>,
    #[serde(skip)]
    pub from: Text,
}

impl Source {
    pub fn field(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.key == key)
    }

    /// Whether it's a dataset's (made at run time, not in the catalog).
    pub fn is_dataset(key: &str) -> bool {
        key.starts_with(DATASET_PREFIX)
    }
}

const fn f(key: &'static str, label: &'static str, kind: Kind, sql: &'static str) -> Field {
    Field {
        key: Cow::Borrowed(key),
        label: Cow::Borrowed(label),
        kind,
        sql: Cow::Borrowed(sql),
        requires: None,
    }
}

/// A field that also needs `requires`.
const fn gated(
    key: &'static str,
    label: &'static str,
    kind: Kind,
    sql: &'static str,
    requires: Requires,
) -> Field {
    Field {
        key: Cow::Borrowed(key),
        label: Cow::Borrowed(label),
        kind,
        sql: Cow::Borrowed(sql),
        requires: Some(requires),
    }
}

/// Reading projects, for fields that name a project.
const PROJECTS: Requires = Requires {
    permission: "project:read",
    module: Some("projects"),
};

const CLIENT: Field = f("client", "Client", Kind::Text, "o.name");

pub const TICKETS: Source = Source {
    key: Cow::Borrowed("tickets"),
    label: Cow::Borrowed("Tickets"),
    description: Cow::Borrowed(
        "Service desk tickets, with their status, queue, assignee and SLA outcome.",
    ),
    module: Some("servicedesk"),
    permission: "ticket:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "sd_tickets t JOIN organizations o ON o.id = t.org_id \
        LEFT JOIN sd_statuses s ON s.id = t.status_id LEFT JOIN sd_queues q ON q.id = t.queue_id \
        LEFT JOIN sd_ticket_types ty ON ty.id = t.type_id LEFT JOIN users au ON au.id = t.assignee_user_id \
        LEFT JOIN teams tm ON tm.id = t.assignee_team_id LEFT JOIN sd_ticket_sla sla ON sla.ticket_id = t.id \
        LEFT JOIN prj_projects pj ON pj.id = t.project_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("status", "Status", Kind::Text, "s.name"),
        f(
            "status_category",
            "Status category",
            Kind::Text,
            "s.category",
        ),
        f(
            "open",
            "Open",
            Kind::Bool,
            "(s.category NOT IN ('resolved', 'closed'))",
        ),
        f("priority", "Priority", Kind::Text, "t.priority"),
        f("type", "Type", Kind::Text, "ty.name"),
        f("queue", "Queue", Kind::Text, "q.name"),
        f("assignee", "Assignee", Kind::Text, "au.display_name"),
        f("team", "Team", Kind::Text, "tm.name"),
        f("source", "Source", Kind::Text, "t.source"),
        gated("project", "Project", Kind::Text, "pj.name", PROJECTS),
        f("created_at", "Created", Kind::Time, "t.created_at"),
        f(
            "first_response_at",
            "First response",
            Kind::Time,
            "t.first_response_at",
        ),
        f("resolved_at", "Resolved", Kind::Time, "t.resolved_at"),
        f("closed_at", "Closed", Kind::Time, "t.closed_at"),
        f(
            "response_minutes",
            "Minutes to first response",
            Kind::Number,
            "(extract(epoch FROM t.first_response_at - t.created_at) / 60)",
        ),
        f(
            "resolution_hours",
            "Hours to resolve",
            Kind::Number,
            "(extract(epoch FROM t.resolved_at - t.created_at) / 3600)",
        ),
        f(
            "response_met",
            "Response SLA met",
            Kind::Bool,
            "sla.response_met",
        ),
        f(
            "resolution_met",
            "Resolution SLA met",
            Kind::Bool,
            "sla.resolution_met",
        ),
    ]),
};

pub const TIME_ENTRIES: Source = Source {
    key: Cow::Borrowed("time_entries"),
    label: Cow::Borrowed("Time entries"),
    description: Cow::Borrowed(
        "Time logged on tickets: who, for which client, what kind of work, and whether it's billable.",
    ),
    module: Some("servicedesk"),
    permission: "ticket:read",
    time_field: Cow::Borrowed("worked_on"),
    from: Cow::Borrowed(
        "sd_time_entries e JOIN organizations o ON o.id = e.org_id LEFT JOIN users u ON u.id = e.user_id \
        LEFT JOIN sd_work_types w ON w.id = e.work_type_id LEFT JOIN sd_tickets t ON t.id = e.ticket_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("technician", "Technician", Kind::Text, "u.display_name"),
        f("work_type", "Work type", Kind::Text, "w.name"),
        f("worked_on", "Worked on", Kind::Date, "e.worked_on"),
        f("hours", "Hours", Kind::Number, "(e.minutes / 60.0)"),
        f("minutes", "Minutes", Kind::Number, "e.minutes"),
        f("billable", "Billable", Kind::Bool, "e.billable"),
        f(
            "billed",
            "Billed",
            Kind::Bool,
            "EXISTS (SELECT 1 FROM billing_billed bb WHERE bb.source_type = 'time_entry' AND bb.source_id = e.id)",
        ),
        f(
            "ticket",
            "Ticket",
            Kind::Text,
            "(t.number_prefix || '-' || t.number)",
        ),
    ]),
};

pub const ASSETS: Source = Source {
    key: Cow::Borrowed("assets"),
    label: Cow::Borrowed("Assets"),
    description: Cow::Borrowed(
        "Configuration items: devices and other assets, with their type, status and warranty.",
    ),
    module: Some("cmdb"),
    permission: "asset:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "assets a JOIN organizations o ON o.id = a.org_id LEFT JOIN cmdb_asset_types ty ON ty.id = a.type_id \
        LEFT JOIN crm_sites si ON si.id = a.site_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("type", "Type", Kind::Text, "ty.name"),
        f("status", "Status", Kind::Text, "a.status"),
        f(
            "manufacturer",
            "Manufacturer",
            Kind::Text,
            "nullif(a.manufacturer, '')",
        ),
        f("model", "Model", Kind::Text, "nullif(a.model, '')"),
        f("site", "Site", Kind::Text, "si.name"),
        f("purchased_on", "Purchased", Kind::Date, "a.purchased_on"),
        f(
            "warranty_ends_on",
            "Warranty ends",
            Kind::Date,
            "a.warranty_ends_on",
        ),
        f(
            "in_warranty",
            "In warranty",
            Kind::Bool,
            "(a.warranty_ends_on >= current_date)",
        ),
        f("created_at", "Added", Kind::Time, "a.created_at"),
    ]),
};

pub const RUNS: Source = Source {
    key: Cow::Borrowed("runs"),
    label: Cow::Borrowed("Workflow runs"),
    description: Cow::Borrowed(
        "Workflow runs: which workflow, how it was triggered, how it ended and how long it took.",
    ),
    module: None,
    permission: "workflow:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "runs r JOIN organizations o ON o.id = r.org_id LEFT JOIN workflows wf ON wf.id = r.workflow_id",
    ),
    fields: Cow::Borrowed(&[
        f("organization", "Organization", Kind::Text, "o.name"),
        f("workflow", "Workflow", Kind::Text, "wf.name"),
        f("status", "Status", Kind::Text, "r.status::text"),
        f("trigger", "Trigger", Kind::Text, "r.trigger_type"),
        f("created_at", "Started", Kind::Time, "r.created_at"),
        f("finished_at", "Finished", Kind::Time, "r.finished_at"),
        f(
            "duration_seconds",
            "Seconds taken",
            Kind::Number,
            "(extract(epoch FROM r.finished_at - r.started_at))",
        ),
    ]),
};

pub const CSAT: Source = Source {
    key: Cow::Borrowed("csat"),
    label: Cow::Borrowed("Satisfaction surveys"),
    description: Cow::Borrowed(
        "Surveys sent when tickets were resolved, and their answers: ratings, comments, who handled the ticket.",
    ),
    module: Some("cx"),
    permission: "ticket:read",
    time_field: Cow::Borrowed("sent_at"),
    from: Cow::Borrowed(
        "cx_surveys v JOIN organizations o ON o.id = v.org_id JOIN sd_tickets t ON t.id = v.ticket_id \
         LEFT JOIN users u ON u.id = v.assignee_user_id LEFT JOIN sd_queues q ON q.id = t.queue_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("technician", "Technician", Kind::Text, "u.display_name"),
        f("queue", "Queue", Kind::Text, "q.name"),
        f(
            "answered",
            "Answered",
            Kind::Bool,
            "(v.responded_at IS NOT NULL)",
        ),
        f("rating", "Rating", Kind::Number, "v.rating"),
        f(
            "satisfaction",
            "Satisfaction %",
            Kind::Number,
            "(CASE WHEN v.rating IS NULL THEN NULL WHEN (v.scale = 'thumbs' AND v.rating = 5) OR (v.scale = 'five' AND v.rating >= 4) THEN 100 ELSE 0 END)",
        ),
        f("channel", "Answered by", Kind::Text, "v.channel"),
        f("sent_at", "Sent", Kind::Time, "v.sent_at"),
        f("responded_at", "Answered", Kind::Time, "v.responded_at"),
    ]),
};

pub const NPS: Source = Source {
    key: Cow::Borrowed("nps"),
    label: Cow::Borrowed("Net promoter answers"),
    description: Cow::Borrowed(
        "Net promoter questions sent to contacts, and their answers (0 to 10).",
    ),
    module: Some("cx"),
    permission: "crm:read",
    time_field: Cow::Borrowed("sent_at"),
    from: Cow::Borrowed(
        "cx_nps n JOIN organizations o ON o.id = n.org_id JOIN crm_contacts c ON c.id = n.contact_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f(
            "contact",
            "Contact",
            Kind::Text,
            "btrim(c.first_name || ' ' || c.last_name)",
        ),
        f("campaign", "Round", Kind::Text, "n.campaign"),
        f(
            "answered",
            "Answered",
            Kind::Bool,
            "(n.responded_at IS NOT NULL)",
        ),
        f("score", "Score", Kind::Number, "n.score"),
        f(
            "category",
            "Promoter, passive or detractor",
            Kind::Text,
            "(CASE WHEN n.score IS NULL THEN NULL WHEN n.score >= 9 THEN 'promoter' WHEN n.score >= 7 THEN 'passive' ELSE 'detractor' END)",
        ),
        f(
            "nps",
            "NPS",
            Kind::Number,
            "(CASE WHEN n.score IS NULL THEN NULL WHEN n.score >= 9 THEN 100 WHEN n.score >= 7 THEN 0 ELSE -100 END)",
        ),
        f("sent_at", "Asked", Kind::Time, "n.sent_at"),
        f("responded_at", "Answered", Kind::Time, "n.responded_at"),
    ]),
};

pub const HEALTH: Source = Source {
    key: Cow::Borrowed("health"),
    label: Cow::Borrowed("Client health"),
    description: Cow::Borrowed("Each client's daily health score, 0 to 100."),
    module: Some("cx"),
    permission: "crm:read",
    time_field: Cow::Borrowed("computed_on"),
    from: Cow::Borrowed("cx_health h JOIN organizations o ON o.id = h.org_id"),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("score", "Health score", Kind::Number, "h.score"),
        f("computed_on", "Day", Kind::Date, "h.computed_on"),
    ]),
};

pub const SENTIMENT: Source = Source {
    key: Cow::Borrowed("sentiment"),
    label: Cow::Borrowed("Client sentiment"),
    description: Cow::Borrowed(
        "The tone of each judged client message, -2 (very negative) to 2 (very positive).",
    ),
    module: Some("cx"),
    permission: "ticket:read",
    time_field: Cow::Borrowed("at"),
    from: Cow::Borrowed("cx_sentiment s JOIN organizations o ON o.id = s.org_id"),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("score", "Sentiment", Kind::Number, "s.score"),
        f("at", "Judged at", Kind::Time, "s.at"),
    ]),
};

/// Dataset sources' keys: `dataset:<dataset key>`.
/// First-year value: one-time plus twelve months of recurring.
const FIRST_YEAR: &str = "(op.amount + 12 * op.recurring)";

pub const OPPORTUNITIES: Source = Source {
    key: Cow::Borrowed("opportunities"),
    label: Cow::Borrowed("Opportunities"),
    description: Cow::Borrowed(
        "Deals in the pipeline: stage, owner, value, forecast category, and whether they were won or lost.",
    ),
    module: Some("sales"),
    permission: "sales:read",
    time_field: Cow::Borrowed("closed_at"),
    from: Cow::Borrowed(
        "sales_opportunities op JOIN organizations o ON o.id = op.org_id \
        LEFT JOIN sales_stages st ON st.id = op.stage_id LEFT JOIN users u ON u.id = op.owner_id \
        LEFT JOIN sales_reasons rs ON rs.id = op.reason_id \
        LEFT JOIN marketing_campaigns mc ON mc.id = op.campaign_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("name", "Name", Kind::Text, "op.name"),
        gated("campaign", "Campaign", Kind::Text, "mc.name", MARKETING),
        f("owner", "Owner", Kind::Text, "u.display_name"),
        f("stage", "Stage", Kind::Text, "st.name"),
        f("status", "Status", Kind::Text, "op.status"),
        f("forecast", "Forecast category", Kind::Text, "op.forecast"),
        f("source", "Source", Kind::Text, "op.source"),
        f("reason", "Won or lost because", Kind::Text, "rs.name"),
        f("won", "Won", Kind::Bool, "(op.status = 'won')"),
        f("open", "Open", Kind::Bool, "(op.status = 'open')"),
        f("amount", "One-time value", Kind::Number, "op.amount"),
        f("recurring", "Monthly value", Kind::Number, "op.recurring"),
        f("first_year", "First-year value", Kind::Number, FIRST_YEAR),
        f(
            "weighted",
            "Weighted value",
            Kind::Number,
            "((op.amount + 12 * op.recurring) * op.probability / 100.0)",
        ),
        f(
            "probability",
            "Probability %",
            Kind::Number,
            "op.probability",
        ),
        f("close_date", "Expected close", Kind::Date, "op.close_date"),
        f("closed_at", "Closed", Kind::Time, "op.closed_at"),
        f("created_at", "Created", Kind::Time, "op.created_at"),
    ]),
};

const MARKETING: Requires = Requires {
    permission: "marketing:read",
    module: Some("marketing"),
};

const SALES: Requires = Requires {
    permission: "sales:read",
    module: Some("sales"),
};

/// Marketing campaigns (ADR-146), with what they cost and brought in.
pub const CAMPAIGNS: Source = Source {
    key: Cow::Borrowed("campaigns"),
    label: Cow::Borrowed("Campaigns"),
    description: Cow::Borrowed(
        "Marketing campaigns: type, status, dates, budget and cost, members and responses, and the deals they brought in.",
    ),
    module: Some("marketing"),
    permission: "marketing:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "marketing_campaigns mc JOIN organizations o ON o.id = mc.org_id \
        LEFT JOIN users u ON u.id = mc.owner_id",
    ),
    fields: Cow::Borrowed(&[
        f("organization", "Run by", Kind::Text, "o.name"),
        f("name", "Name", Kind::Text, "mc.name"),
        f("kind", "Type", Kind::Text, "mc.kind"),
        f("status", "Status", Kind::Text, "mc.status"),
        f("owner", "Owner", Kind::Text, "u.display_name"),
        f("starts_on", "Starts", Kind::Date, "mc.starts_on"),
        f("ends_on", "Ends", Kind::Date, "mc.ends_on"),
        f("budget", "Budget", Kind::Number, "mc.budget"),
        f("actual_cost", "Actual cost", Kind::Number, "mc.actual_cost"),
        f(
            "expected_revenue",
            "Expected revenue",
            Kind::Number,
            "mc.expected_revenue",
        ),
        f(
            "members",
            "Members",
            Kind::Number,
            "(SELECT count(*) FROM marketing_campaign_members m WHERE m.campaign_id = mc.id)",
        ),
        f(
            "responded",
            "Responded",
            Kind::Number,
            "(SELECT count(*) FROM marketing_campaign_members m WHERE m.campaign_id = mc.id \
              AND m.status IN ('responded', 'registered', 'attended', 'converted'))",
        ),
        gated(
            "won_value",
            "Won value (first year)",
            Kind::Number,
            "(SELECT coalesce(sum(op.amount + 12 * op.recurring), 0) FROM sales_opportunities op \
              WHERE op.campaign_id = mc.id AND op.status = 'won' AND op.currency = mc.currency)",
            SALES,
        ),
        f("created_at", "Created", Kind::Time, "mc.created_at"),
    ]),
};

/// Contacts in campaigns and how they responded.
pub const CAMPAIGN_MEMBERS: Source = Source {
    key: Cow::Borrowed("campaign_members"),
    label: Cow::Borrowed("Campaign members"),
    description: Cow::Borrowed(
        "Contacts in marketing campaigns: the campaign, the contact's company, and how they responded.",
    ),
    module: Some("marketing"),
    permission: "marketing:read",
    time_field: Cow::Borrowed("added_at"),
    from: Cow::Borrowed(
        "marketing_campaign_members m JOIN marketing_campaigns mc ON mc.id = m.campaign_id \
        JOIN crm_contacts ct ON ct.id = m.contact_id JOIN organizations o ON o.id = ct.org_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("campaign", "Campaign", Kind::Text, "mc.name"),
        f("campaign_kind", "Campaign type", Kind::Text, "mc.kind"),
        f("status", "Status", Kind::Text, "m.status"),
        f(
            "responded",
            "Responded",
            Kind::Bool,
            "(m.status IN ('responded', 'registered', 'attended', 'converted'))",
        ),
        f(
            "contact",
            "Contact",
            Kind::Text,
            "btrim(ct.first_name || ' ' || ct.last_name)",
        ),
        f("added_at", "Added", Kind::Time, "m.added_at"),
        f("responded_at", "Responded at", Kind::Time, "m.responded_at"),
    ]),
};

pub const QUOTES: Source = Source {
    key: Cow::Borrowed("quotes"),
    label: Cow::Borrowed("Quotes"),
    description: Cow::Borrowed(
        "Quotes: who they're for, their status and when they were sent and answered.",
    ),
    module: Some("sales"),
    permission: "sales:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "sales_quotes q JOIN organizations o ON o.id = q.org_id LEFT JOIN users u ON u.id = q.owner_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("title", "Title", Kind::Text, "q.title"),
        f("owner", "Owner", Kind::Text, "u.display_name"),
        f("status", "Status", Kind::Text, "q.status"),
        f(
            "accepted",
            "Accepted",
            Kind::Bool,
            "(q.status = 'accepted')",
        ),
        f("revision", "Revision", Kind::Number, "q.revision"),
        f("sent_at", "Sent", Kind::Time, "q.sent_at"),
        f("decided_at", "Answered", Kind::Time, "q.decided_at"),
        f(
            "days_to_answer",
            "Days to answer",
            Kind::Number,
            "(extract(epoch FROM q.decided_at - q.sent_at) / 86400.0)",
        ),
        f("created_at", "Created", Kind::Time, "q.created_at"),
    ]),
};

pub const SALES_ACTIVITIES: Source = Source {
    key: Cow::Borrowed("sales_activities"),
    label: Cow::Borrowed("Sales activities"),
    description: Cow::Borrowed(
        "Tasks, calls, meetings, notes and logged emails on deals and leads.",
    ),
    module: Some("sales"),
    permission: "sales:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "sales_activities a JOIN organizations o ON o.id = a.org_id LEFT JOIN users u ON u.id = a.owner_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("kind", "Kind", Kind::Text, "a.kind"),
        f("owner", "Owner", Kind::Text, "u.display_name"),
        f("done", "Done", Kind::Bool, "(a.done_at IS NOT NULL)"),
        f("direction", "Email direction", Kind::Text, "a.direction"),
        f("minutes", "Minutes", Kind::Number, "a.duration_minutes"),
        f("due_at", "Due", Kind::Time, "a.due_at"),
        f("created_at", "Logged", Kind::Time, "a.created_at"),
    ]),
};

/// An invoice's total.
const INVOICE_TOTAL: &str = "(SELECT coalesce(sum(round(l.quantity * l.unit_price, 2)), 0) \
    FROM billing_invoice_lines l WHERE l.invoice_id = i.id)";

pub const INVOICES: Source = Source {
    key: Cow::Borrowed("invoices"),
    label: Cow::Borrowed("Invoices"),
    description: Cow::Borrowed(
        "Invoices and credit memos: client, status, totals, what's still owed and how overdue (from the accounting system, once synced).",
    ),
    module: Some("billing"),
    permission: "billing:read",
    time_field: Cow::Borrowed("issued_on"),
    from: Cow::Borrowed(
        "billing_invoices i JOIN organizations o ON o.id = i.org_id \
        LEFT JOIN billing_invoice_syncs sy ON sy.invoice_id = i.id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("number", "Number", Kind::Text, "('INV-' || i.number)"),
        f("kind", "Kind", Kind::Text, "i.kind"),
        f("status", "Status", Kind::Text, "i.status"),
        f("currency", "Currency", Kind::Text, "i.currency"),
        f("sent", "Sent", Kind::Bool, "(i.status = 'sent')"),
        f("total", "Total", Kind::Number, INVOICE_TOTAL),
        f(
            "owed",
            "Still owed",
            Kind::Number,
            "(CASE WHEN i.status = 'sent' AND i.kind = 'invoice' THEN coalesce(sy.amount_due, \
              (SELECT coalesce(sum(round(l.quantity * l.unit_price, 2)), 0) FROM billing_invoice_lines l \
                WHERE l.invoice_id = i.id)) ELSE 0 END)",
        ),
        f(
            "overdue",
            "Overdue",
            Kind::Bool,
            "(i.status = 'sent' AND i.kind = 'invoice' AND i.due_on < current_date \
              AND coalesce(sy.amount_due, 1) <> 0)",
        ),
        f("paid", "Paid", Kind::Bool, "(sy.amount_due = 0)"),
        f(
            "aging",
            "Aging",
            Kind::Text,
            "(CASE WHEN i.status <> 'sent' OR i.kind <> 'invoice' OR coalesce(sy.amount_due, 1) = 0 THEN 'Settled' \
              WHEN i.due_on IS NULL OR i.due_on >= current_date THEN 'Not yet due' \
              WHEN current_date - i.due_on <= 30 THEN '1–30 days' \
              WHEN current_date - i.due_on <= 60 THEN '31–60 days' \
              WHEN current_date - i.due_on <= 90 THEN '61–90 days' ELSE 'Over 90 days' END)",
        ),
        f("synced", "Synced", Kind::Bool, "(sy.status = 'synced')"),
        f("issued_on", "Issued", Kind::Date, "i.issued_on"),
        f("due_on", "Due", Kind::Date, "i.due_on"),
        f("created_at", "Created", Kind::Time, "i.created_at"),
    ]),
};

pub const INVOICE_LINES: Source = Source {
    key: Cow::Borrowed("invoice_lines"),
    label: Cow::Borrowed("Invoice lines"),
    description: Cow::Borrowed(
        "What was billed, line by line: time, products, recurring charges, project fees and manual lines.",
    ),
    module: Some("billing"),
    permission: "billing:read",
    time_field: Cow::Borrowed("issued_on"),
    from: Cow::Borrowed(
        "billing_invoice_lines l JOIN billing_invoices i ON i.id = l.invoice_id \
        JOIN organizations o ON o.id = l.org_id LEFT JOIN catalog_products p ON p.id = l.product_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("kind", "Kind", Kind::Text, "l.kind"),
        f("product", "Product", Kind::Text, "p.name"),
        f("description", "Description", Kind::Text, "l.description"),
        f("status", "Invoice status", Kind::Text, "i.status"),
        f("sent", "Sent", Kind::Bool, "(i.status = 'sent')"),
        f("edited", "Changed by hand", Kind::Bool, "l.edited"),
        f("quantity", "Quantity", Kind::Number, "l.quantity"),
        f(
            "amount",
            "Amount",
            Kind::Number,
            "round(l.quantity * l.unit_price, 2)",
        ),
        f("issued_on", "Issued", Kind::Date, "i.issued_on"),
    ]),
};

pub const EXPENSES: Source = Source {
    key: Cow::Borrowed("expenses"),
    label: Cow::Borrowed("Expenses"),
    description: Cow::Borrowed(
        "Expenses and mileage: who spent, for which client, project and category, whether billable or paid back, and their status.",
    ),
    module: Some("expenses"),
    permission: "expense:read",
    time_field: Cow::Borrowed("spent_on"),
    from: Cow::Borrowed(
        "exp_entries x JOIN organizations o ON o.id = x.org_id JOIN users u ON u.id = x.user_id \
        JOIN exp_categories c ON c.id = x.category_id LEFT JOIN prj_projects p ON p.id = x.project_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("person", "Person", Kind::Text, "u.display_name"),
        f("category", "Category", Kind::Text, "c.name"),
        gated("project", "Project", Kind::Text, "p.name", PROJECTS),
        f("status", "Status", Kind::Text, "x.status"),
        f("billable", "Billable", Kind::Bool, "x.billable"),
        f("reimbursable", "Paid back", Kind::Bool, "x.reimbursable"),
        f("mileage", "Mileage", Kind::Bool, "(c.kind = 'mileage')"),
        f("currency", "Currency", Kind::Text, "x.currency"),
        f("amount", "Amount", Kind::Number, "x.amount"),
        f("tax", "Tax", Kind::Number, "x.tax"),
        f(
            "billed_amount",
            "Billed (marked up)",
            Kind::Number,
            "(CASE WHEN x.billable THEN round(x.amount * (1 + x.markup_pct / 100), 2) ELSE 0 END)",
        ),
        f("distance", "Distance", Kind::Number, "x.distance"),
        f("spent_on", "Spent", Kind::Date, "x.spent_on"),
    ]),
};

pub const COMPLIANCE_CONTROLS: Source = Source {
    key: Cow::Borrowed("compliance_controls"),
    label: Cow::Borrowed("Compliance controls"),
    description: Cow::Borrowed(
        "Each control in each compliance program: how far it's implemented, whose responsibility it is, and its owner.",
    ),
    module: Some("grc"),
    permission: "grc:read",
    time_field: Cow::Borrowed("updated_at"),
    from: Cow::Borrowed(
        "grc_control_implementations ci JOIN organizations o ON o.id = ci.org_id \
        JOIN grc_programs pg ON pg.id = ci.program_id JOIN grc_controls ct ON ct.id = ci.control_id \
        LEFT JOIN users u ON u.id = ci.owner_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("program", "Program", Kind::Text, "pg.name"),
        f("control", "Control", Kind::Text, "ct.name"),
        f("control_ref", "Control ref", Kind::Text, "ct.ref"),
        f("status", "Status", Kind::Text, "ci.status"),
        f(
            "implemented",
            "Implemented",
            Kind::Bool,
            "(ci.status = 'implemented')",
        ),
        f(
            "responsibility",
            "Responsibility",
            Kind::Text,
            "ci.responsibility",
        ),
        f("owner", "Owner", Kind::Text, "u.display_name"),
        f("target_date", "Target date", Kind::Date, "ci.target_date"),
        f("updated_at", "Updated", Kind::Time, "ci.updated_at"),
    ]),
};

pub const EVIDENCE: Source = Source {
    key: Cow::Borrowed("evidence"),
    label: Cow::Borrowed("Compliance evidence"),
    description: Cow::Borrowed(
        "Evidence kept for controls: files, notes, links and automated test results, with when they expire.",
    ),
    module: Some("grc"),
    permission: "grc:read",
    time_field: Cow::Borrowed("collected_at"),
    from: Cow::Borrowed(
        "grc_evidence ev JOIN organizations o ON o.id = ev.org_id \
        JOIN grc_programs pg ON pg.id = ev.program_id JOIN grc_controls ct ON ct.id = ev.control_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("program", "Program", Kind::Text, "pg.name"),
        f("control", "Control", Kind::Text, "ct.name"),
        f("kind", "Kind", Kind::Text, "ev.kind"),
        f("source", "From", Kind::Text, "ev.source"),
        f("passed", "Test passed", Kind::Bool, "ev.passed"),
        f(
            "current",
            "Current",
            Kind::Bool,
            "(ev.superseded_by IS NULL AND (ev.valid_until IS NULL OR ev.valid_until >= current_date))",
        ),
        f("valid_until", "Valid until", Kind::Date, "ev.valid_until"),
        f("collected_at", "Collected", Kind::Time, "ev.collected_at"),
    ]),
};

pub const RISKS: Source = Source {
    key: Cow::Borrowed("risks"),
    label: Cow::Borrowed("Risks"),
    description: Cow::Borrowed(
        "The risk register: each risk's inherent and residual score, treatment, status and owner.",
    ),
    module: Some("grc"),
    permission: "grc:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "grc_risks rk JOIN organizations o ON o.id = rk.org_id LEFT JOIN users u ON u.id = rk.owner_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("title", "Risk", Kind::Text, "rk.title"),
        f("category", "Category", Kind::Text, "rk.category"),
        f("status", "Status", Kind::Text, "rk.status"),
        f("treatment", "Treatment", Kind::Text, "rk.treatment"),
        f("owner", "Owner", Kind::Text, "u.display_name"),
        f(
            "inherent",
            "Inherent score",
            Kind::Number,
            "(rk.inherent_likelihood * rk.inherent_impact)",
        ),
        f(
            "current",
            "Current score",
            Kind::Number,
            "(coalesce(rk.residual_likelihood, rk.inherent_likelihood) * coalesce(rk.residual_impact, rk.inherent_impact))",
        ),
        f(
            "annual_loss_high",
            "Annual loss (high)",
            Kind::Number,
            "rk.annual_loss_high",
        ),
        f(
            "next_review_on",
            "Next review",
            Kind::Date,
            "rk.next_review_on",
        ),
        f("created_at", "Recorded", Kind::Time, "rk.created_at"),
    ]),
};

pub const ALIGNMENT: Source = Source {
    key: Cow::Borrowed("alignment"),
    label: Cow::Borrowed("Alignment with standards"),
    description: Cow::Borrowed(
        "Each client's advisory alignment score, 0 to 100, on each day it changed.",
    ),
    module: Some("advisory"),
    permission: "advisory:read",
    time_field: Cow::Borrowed("day"),
    from: Cow::Borrowed("adv_alignment_scores al JOIN organizations o ON o.id = al.org_id"),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("score", "Alignment", Kind::Number, "al.score"),
        f("day", "Day", Kind::Date, "al.day"),
    ]),
};

pub const RECOMMENDATIONS: Source = Source {
    key: Cow::Borrowed("recommendations"),
    label: Cow::Borrowed("Recommendations"),
    description: Cow::Borrowed(
        "Advisory recommendations: priority, cost, target quarter and the client's decision.",
    ),
    module: Some("advisory"),
    permission: "advisory:read",
    time_field: Cow::Borrowed("created_at"),
    from: Cow::Borrowed(
        "adv_recommendations rc JOIN organizations o ON o.id = rc.org_id \
        LEFT JOIN adv_initiatives ini ON ini.id = rc.initiative_id",
    ),
    fields: Cow::Borrowed(&[
        CLIENT,
        f("title", "Recommendation", Kind::Text, "rc.title"),
        f("initiative", "Initiative", Kind::Text, "ini.title"),
        f("category", "Category", Kind::Text, "rc.category"),
        f("source", "From", Kind::Text, "rc.source"),
        f("priority", "Priority", Kind::Text, "rc.priority"),
        f("status", "Status", Kind::Text, "rc.status"),
        f(
            "target_quarter",
            "Target quarter",
            Kind::Text,
            "rc.target_quarter",
        ),
        f(
            "one_time_cost",
            "One-time cost",
            Kind::Number,
            "rc.one_time_cost",
        ),
        f(
            "recurring_cost",
            "Monthly cost",
            Kind::Number,
            "rc.recurring_cost",
        ),
        f("currency", "Currency", Kind::Text, "rc.currency"),
        f("decided_at", "Decided", Kind::Time, "rc.decided_at"),
        f("created_at", "Recommended", Kind::Time, "rc.created_at"),
    ]),
};

pub const DATASET_PREFIX: &str = "dataset:";

/// Every source, in display order.
pub const SOURCES: &[Source] = &[
    TICKETS,
    TIME_ENTRIES,
    ASSETS,
    RUNS,
    CSAT,
    NPS,
    HEALTH,
    SENTIMENT,
    OPPORTUNITIES,
    QUOTES,
    SALES_ACTIVITIES,
    CAMPAIGNS,
    CAMPAIGN_MEMBERS,
    INVOICES,
    INVOICE_LINES,
    EXPENSES,
    COMPLIANCE_CONTROLS,
    EVIDENCE,
    RISKS,
    ALIGNMENT,
    RECOMMENDATIONS,
];

pub fn source(key: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|s| s.key == key)
}

//! Sales activities (ADR-070): tasks, calls, meetings, notes and logged
//! emails, on a lead, an opportunity (and its quote) or a contact.
//!
//! An activity lives at the organization of what it's about: a lead's at
//! the provider that captured it; an opportunity's, quote's or contact's at
//! the client. Tasks have an owner and a due time, and are done or not; a
//! task given to someone else tells them.
//!
//! A meeting with a start goes on its owner's calendar (sc-255): it raises
//! `sales.meeting.booked`, `.moved` and `.cancelled`, which the calendar
//! sync pack writes to Microsoft 365 like a ticket's appointment, and it
//! shows on the dispatch board.
//!
//! Emails arrive through a mailbox set to log sales email: [`log_email`]
//! files the message on each contact it's from or to (on their client's
//! latest open opportunity, if any), and on open leads with those addresses.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{SalesError, SalesResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = SalesActivityKind)]
pub enum Kind {
    Task,
    Call,
    Meeting,
    Note,
    Email,
}

impl Kind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Call => "call",
            Self::Meeting => "meeting",
            Self::Note => "note",
            Self::Email => "email",
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SalesActivity)]
pub struct Activity {
    pub id: Uuid,
    pub org_id: Uuid,
    pub kind: Kind,
    pub subject: String,
    pub body: String,
    pub lead_id: Option<Uuid>,
    pub lead_name: Option<String>,
    pub opportunity_id: Option<Uuid>,
    pub opportunity_name: Option<String>,
    pub quote_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    pub contact_name: Option<String>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub due_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub starts_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub ends_at: Option<OffsetDateTime>,
    pub duration_minutes: Option<i32>,
    pub outcome: Option<String>,
    pub location: Option<String>,
    /// Emails: `in` (from them) or `out` (to them).
    pub direction: Option<String>,
    pub email_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub done_at: Option<OffsetDateTime>,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const SELECT: &str = "SELECT a.id, a.org_id, a.kind, a.subject, a.body, a.lead_id, \
        l.company_name AS lead_name, \
        a.opportunity_id, o.name AS opportunity_name, a.quote_id, a.contact_id, \
        nullif(btrim(coalesce(c.first_name, '') || ' ' || coalesce(c.last_name, '')), '') AS contact_name, \
        a.owner_id, u.display_name AS owner_name, a.due_at, a.starts_at, a.ends_at, a.duration_minutes, \
        a.outcome, a.location, a.direction, a.email_id, a.done_at, b.display_name AS created_by_name, a.created_at \
   FROM sales_activities a \
   LEFT JOIN sales_leads l ON l.id = a.lead_id \
   LEFT JOIN sales_opportunities o ON o.id = a.opportunity_id \
   LEFT JOIN crm_contacts c ON c.id = a.contact_id \
   LEFT JOIN users u ON u.id = a.owner_id \
   LEFT JOIN users b ON b.id = a.created_by";

/// How long a meeting with neither an end nor a length is taken to last.
pub const DEFAULT_MEETING_MINUTES: i64 = 30;

/// When a meeting ends: its own end (after its start), else its start
/// plus its length, else [`DEFAULT_MEETING_MINUTES`] later.
#[must_use]
pub fn meeting_end(
    starts_at: OffsetDateTime,
    ends_at: Option<OffsetDateTime>,
    duration_minutes: Option<i32>,
) -> OffsetDateTime {
    match ends_at {
        Some(e) if e > starts_at => e,
        _ => {
            let minutes = duration_minutes
                .map(i64::from)
                .filter(|m| *m > 0)
                .unwrap_or(DEFAULT_MEETING_MINUTES);
            starts_at + time::Duration::minutes(minutes)
        }
    }
}

/// The same, in SQL, over `sales_activities a`.
const MEETING_END: &str = "CASE WHEN a.ends_at > a.starts_at THEN a.ends_at \
        ELSE a.starts_at + make_interval(mins => coalesce(nullif(a.duration_minutes, 0), 30)) END";

impl Activity {
    /// A meeting on someone's calendar: its owner, start and end. None for
    /// other kinds, and meetings with no start or no owner.
    #[must_use]
    pub fn calendar_slot(&self) -> Option<(Uuid, OffsetDateTime, OffsetDateTime)> {
        if self.kind != Kind::Meeting {
            return None;
        }
        let (owner, start) = (self.owner_id?, self.starts_at?);
        Some((
            owner,
            start,
            meeting_end(start, self.ends_at, self.duration_minutes),
        ))
    }

    /// Where it is in Huxley: its opportunity's or lead's page.
    #[must_use]
    pub fn link(&self) -> String {
        match (self.opportunity_id, self.lead_id) {
            (Some(o), _) => format!("/sales/opportunities/{o}"),
            (None, Some(l)) => format!("/sales/leads/{l}"),
            _ => "/sales/activities".to_owned(),
        }
    }
}

/// A sales meeting on someone's calendar, for the dispatch board.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = SalesMeeting)]
pub struct Meeting {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    /// None when you can't read the deal (it still shows as busy).
    pub subject: Option<String>,
    pub location: Option<String>,
    pub opportunity_id: Option<Uuid>,
    pub lead_id: Option<Uuid>,
    /// The opportunity's name, or the lead's company.
    pub about: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub starts_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub ends_at: OffsetDateTime,
}

impl Meeting {
    /// Leaves only that it's a meeting, and when.
    pub fn hide_details(&mut self) {
        self.subject = None;
        self.location = None;
        self.opportunity_id = None;
        self.lead_id = None;
        self.about = None;
    }
}

/// These people's meetings overlapping `[from, to)`, by start (done ones
/// too: they happened then). Run in a scope that sees them.
pub async fn meetings_between(
    conn: &mut PgConnection,
    people: &[Uuid],
    from: OffsetDateTime,
    to: OffsetDateTime,
) -> SalesResult<Vec<Meeting>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT a.id, a.org_id, a.owner_id AS user_id, a.subject, a.location, a.opportunity_id, a.lead_id, \
                coalesce(o.name, l.company_name) AS about, a.starts_at, {MEETING_END} AS ends_at \
           FROM sales_activities a \
           LEFT JOIN sales_leads l ON l.id = a.lead_id \
           LEFT JOIN sales_opportunities o ON o.id = a.opportunity_id \
          WHERE a.kind = 'meeting' AND a.owner_id = ANY($1) AND a.starts_at < $3 AND {MEETING_END} > $2 \
          ORDER BY a.starts_at"
    )))
    .bind(people)
    .bind(from)
    .bind(to)
    .fetch_all(conn)
    .await?)
}

/// Who has meetings overlapping `[from, to)` (sc-279), at these
/// organizations, or anywhere when `orgs` is `None`.
pub async fn meeting_owners_between(
    conn: &mut PgConnection,
    from: OffsetDateTime,
    to: OffsetDateTime,
    orgs: Option<&[Uuid]>,
) -> SalesResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT DISTINCT a.owner_id FROM sales_activities a \
          WHERE a.kind = 'meeting' AND a.owner_id IS NOT NULL AND a.starts_at < $2 AND {MEETING_END} > $1 \
            AND ($3::uuid[] IS NULL OR a.org_id = ANY($3))"
    )))
    .bind(from)
    .bind(to)
    .bind(orgs.map(<[Uuid]>::to_vec))
    .fetch_all(conn)
    .await?)
}

/// Raises `sales.meeting.booked`, `.moved` or `.cancelled` for a meeting
/// (what the calendar sync pack listens for).
async fn announce_meeting(
    conn: &mut PgConnection,
    event_type: &'static str,
    a: &Activity,
    previous_owner: Option<Uuid>,
) -> SalesResult<()> {
    let at = |t: Option<OffsetDateTime>| {
        t.and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
    };
    let slot = a.calendar_slot();
    outbox::emit(
        conn,
        DomainEvent {
            event_type,
            org_id: Some(a.org_id),
            subject_type: "sales_activity",
            subject_id: a.id,
            payload: json!({
                "activityId": a.id, "subject": a.subject, "userId": a.owner_id,
                "previousUserId": previous_owner,
                "opportunityId": a.opportunity_id, "leadId": a.lead_id,
                "startsAt": at(slot.map(|s| s.1)), "endsAt": at(slot.map(|s| s.2)),
            }),
        },
    )
    .await?;
    Ok(())
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Filter {
    pub lead_id: Option<Uuid>,
    pub opportunity_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    /// Someone's.
    pub owner_id: Option<Uuid>,
    /// Only yours (the API fills in the owner).
    #[serde(default)]
    pub mine: bool,
    /// Only tasks not yet done (and meetings to come).
    #[serde(default)]
    pub open: bool,
    pub kind: Option<Kind>,
    /// At most this many (default 100, at most 500).
    pub limit: Option<i64>,
}

/// Activities, newest first; open ones by when they're due.
pub async fn list(conn: &mut PgConnection, filter: &Filter) -> SalesResult<Vec<Activity>> {
    let order = if filter.open {
        "coalesce(a.due_at, a.starts_at) NULLS LAST, a.created_at"
    } else {
        "coalesce(a.starts_at, a.created_at) DESC, a.id DESC"
    };
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR a.lead_id = $1) \
            AND ($2::uuid IS NULL OR a.opportunity_id = $2) AND ($3::uuid IS NULL OR a.contact_id = $3) \
            AND ($4::uuid IS NULL OR a.owner_id = $4) \
            AND (NOT $5 OR (a.done_at IS NULL AND (a.kind = 'task' OR (a.kind = 'meeting' AND a.starts_at > now())))) \
            AND ($6::text IS NULL OR a.kind = $6) \
          ORDER BY {order} LIMIT $7"
    )))
    .bind(filter.lead_id)
    .bind(filter.opportunity_id)
    .bind(filter.contact_id)
    .bind(filter.owner_id)
    .bind(filter.open)
    .bind(filter.kind.map(Kind::as_str))
    .bind(filter.limit.unwrap_or(100).clamp(1, 500))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> SalesResult<Activity> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE a.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(SalesError::NotFound)
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> SalesResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM sales_activities WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SalesActivityInput)]
pub struct ActivityInput {
    pub kind: Kind,
    pub subject: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub lead_id: Option<Uuid>,
    #[serde(default)]
    pub opportunity_id: Option<Uuid>,
    #[serde(default)]
    pub quote_id: Option<Uuid>,
    #[serde(default)]
    pub contact_id: Option<Uuid>,
    /// Who it's for (default: you).
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub due_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub starts_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub ends_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub duration_minutes: Option<i32>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    /// Done already (calls, meetings and notes that happened).
    #[serde(default)]
    pub done: bool,
}

/// Where an activity on these records belongs: the opportunity's, quote's
/// or contact's client, or the lead's provider. Run in system scope (the
/// caller then checks access there).
pub async fn org_for(conn: &mut PgConnection, input: &ActivityInput) -> SalesResult<Uuid> {
    let mut orgs: Vec<Uuid> = Vec::new();
    for (sql, id) in [
        (
            "SELECT org_id FROM sales_opportunities WHERE id = $1",
            input.opportunity_id,
        ),
        (
            "SELECT org_id FROM sales_quotes WHERE id = $1",
            input.quote_id,
        ),
        (
            "SELECT org_id FROM crm_contacts WHERE id = $1",
            input.contact_id,
        ),
        (
            "SELECT org_id FROM sales_leads WHERE id = $1",
            input.lead_id,
        ),
    ] {
        let Some(id) = id else { continue };
        let org: Option<Uuid> = sqlx::query_scalar(sql)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
        orgs.push(org.ok_or(SalesError::NotFound)?);
    }
    let Some(first) = orgs.first().copied() else {
        return Err(SalesError::invalid(
            "opportunityId",
            "say what it's about: a lead, opportunity, quote or contact",
        ));
    };
    // A lead's activity stands alone; the others must agree.
    if input.lead_id.is_none() && orgs.iter().any(|o| *o != first) {
        return Err(SalesError::invalid(
            "contactId",
            "these records belong to different clients",
        ));
    }
    Ok(first)
}

struct Checked {
    subject: String,
    outcome: Option<String>,
    location: Option<String>,
}

fn check(input: &ActivityInput) -> SalesResult<Checked> {
    if input.kind == Kind::Email {
        return Err(SalesError::invalid(
            "kind",
            "emails are logged from a sales mailbox",
        ));
    }
    if input.body.chars().count() > 20000 {
        return Err(SalesError::invalid("body", "at most 20000 characters"));
    }
    if let (Some(s), Some(e)) = (input.starts_at, input.ends_at)
        && e < s
    {
        return Err(SalesError::invalid("endsAt", "ends before it starts"));
    }
    if input
        .duration_minutes
        .is_some_and(|d| !(0..=1440).contains(&d))
    {
        return Err(SalesError::invalid("durationMinutes", "0 to 1440"));
    }
    Ok(Checked {
        subject: required("subject", &input.subject, 300)?,
        outcome: text("outcome", input.outcome.as_deref(), 100)?,
        location: text("location", input.location.as_deref(), 300)?,
    })
}

/// Refuses a meeting booked over one of its owner's ticket appointments
/// (sc-297; the reverse of the appointment check, sc-278). `existing` is the
/// meeting being changed: it's checked only when its time or owner moves.
/// Meetings logged as done (they've happened) aren't checked.
///
/// Run in system scope: the appointment may be on a ticket the caller can't
/// read, so the error says only that there's one, not which.
pub async fn check_free(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &ActivityInput,
    existing: Option<Uuid>,
) -> SalesResult<()> {
    if input.kind != Kind::Meeting || input.done {
        return Ok(());
    }
    let Some(start) = input.starts_at else {
        return Ok(());
    };
    let end = meeting_end(start, input.ends_at, input.duration_minutes);
    let owner = match existing {
        Some(id) => {
            let before = get(&mut *conn, id).await?;
            let owner = input.owner_id.or(before.owner_id);
            let unmoved = before
                .calendar_slot()
                .is_some_and(|(o, s, e)| Some(o) == owner && s == start && e == end);
            if before.done_at.is_some() || unmoved {
                return Ok(());
            }
            owner
        }
        None => input.owner_id.or(ctx.actor.id()),
    };
    let Some(owner) = owner else {
        return Ok(());
    };
    let person: Option<String> = sqlx::query_scalar(
        "SELECT u.display_name FROM users u \
          WHERE u.id = $1 AND EXISTS (SELECT 1 FROM sd_appointments a \
                 WHERE a.user_id = u.id AND a.starts_at < $3 AND a.ends_at > $2)",
    )
    .bind(owner)
    .bind(start)
    .bind(end)
    .fetch_optional(&mut *conn)
    .await?;
    match person {
        Some(person) => Err(SalesError::invalid(
            "startsAt",
            format!("{person} has a ticket appointment then"),
        )),
        None => Ok(()),
    }
}

pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &ActivityInput,
) -> SalesResult<Activity> {
    let c = check(input)?;
    let owner = input.owner_id.or(ctx.actor.id());
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sales_activities (id, org_id, kind, subject, body, lead_id, opportunity_id, quote_id, contact_id, \
            owner_id, due_at, starts_at, ends_at, duration_minutes, outcome, location, done_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, \
                 CASE WHEN $17 OR $3 = 'note' THEN now() END, $18)",
    )
    .bind(id)
    .bind(org_id)
    .bind(input.kind)
    .bind(&c.subject)
    .bind(input.body.trim())
    .bind(input.lead_id)
    .bind(input.opportunity_id)
    .bind(input.quote_id)
    .bind(input.contact_id)
    .bind(owner)
    .bind(input.due_at)
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.duration_minutes)
    .bind(&c.outcome)
    .bind(&c.location)
    .bind(input.done)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let a = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sales_activity.created")
            .org(org_id)
            .target("sales_activity", id)
            .details(json!({ "kind": input.kind, "subject": c.subject })),
    )
    .await?;
    // Its owner hears about a task from the Sales notifications pack
    // (`notify-task`, sc-333).
    emit(&mut *conn, "sales.activity.created", ctx, &a, json!({})).await?;
    if a.calendar_slot().is_some() {
        announce_meeting(&mut *conn, "sales.meeting.booked", &a, None).await?;
    }
    Ok(a)
}

/// Raises `event` about `a`: what it is, who did it (`actorId`), what it's
/// about (`about`: the deal, lead or contact) and where it is (`link`),
/// plus `extra`.
async fn emit(
    conn: &mut PgConnection,
    event: &'static str,
    ctx: &RequestContext,
    a: &Activity,
    extra: serde_json::Value,
) -> SalesResult<()> {
    let rfc = |t: Option<OffsetDateTime>| {
        t.and_then(|d| {
            d.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
    };
    let about = a
        .opportunity_name
        .as_deref()
        .or(a.lead_name.as_deref())
        .or(a.contact_name.as_deref())
        .unwrap_or("a deal");
    let mut payload = json!({
        "activityId": a.id, "kind": a.kind, "subject": a.subject, "ownerId": a.owner_id,
        "ownerName": a.owner_name, "leadId": a.lead_id, "opportunityId": a.opportunity_id,
        "contactId": a.contact_id, "dueAt": rfc(a.due_at), "startsAt": rfc(a.starts_at),
        "done": a.done_at.is_some(), "about": about, "actorId": ctx.actor.id(), "link": a.link(),
    });
    if let (Some(map), serde_json::Value::Object(more)) = (payload.as_object_mut(), extra) {
        map.extend(more);
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(a.org_id),
            subject_type: "sales_activity",
            subject_id: a.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &ActivityInput,
) -> SalesResult<Activity> {
    let before = get(&mut *conn, id).await?;
    if before.kind == Kind::Email {
        return Err(SalesError::Conflict("a logged email doesn't change".into()));
    }
    let c = check(input)?;
    sqlx::query(
        "UPDATE sales_activities SET kind = $2, subject = $3, body = $4, owner_id = $5, due_at = $6, starts_at = $7, \
            ends_at = $8, duration_minutes = $9, outcome = $10, location = $11, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(input.kind)
    .bind(&c.subject)
    .bind(input.body.trim())
    .bind(input.owner_id.or(before.owner_id))
    .bind(input.due_at)
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.duration_minutes)
    .bind(&c.outcome)
    .bind(&c.location)
    .execute(&mut *conn)
    .await?;
    let a = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("sales_activity.updated")
            .org(a.org_id)
            .target("sales_activity", id)
            .details(json!({ "subject": c.subject })),
    )
    .await?;
    // What changed, for workflows (a new owner hears about a task from
    // the Sales notifications pack).
    let mut change = serde_json::Map::new();
    if a.owner_id != before.owner_id {
        change.insert(
            "owner".into(),
            json!({ "from": before.owner_id, "to": a.owner_id }),
        );
    }
    if a.kind != before.kind {
        change.insert("kind".into(), json!({ "from": before.kind, "to": a.kind }));
    }
    if a.subject != before.subject {
        change.insert(
            "subject".into(),
            json!({ "from": before.subject, "to": a.subject }),
        );
    }
    if a.due_at != before.due_at || a.calendar_slot() != before.calendar_slot() {
        change.insert("when".into(), json!({}));
    }
    emit(
        &mut *conn,
        "sales.activity.updated",
        ctx,
        &a,
        json!({ "change": change }),
    )
    .await?;
    // On a calendar before or after: keep it in step (or take it off).
    let previous = before.owner_id.filter(|o| Some(*o) != a.owner_id);
    if a.calendar_slot().is_some() {
        if a.calendar_slot() != before.calendar_slot()
            || a.subject != before.subject
            || a.location != before.location
            || a.body != before.body
        {
            announce_meeting(&mut *conn, "sales.meeting.moved", &a, previous).await?;
        }
    } else if before.calendar_slot().is_some() {
        announce_meeting(&mut *conn, "sales.meeting.cancelled", &a, previous).await?;
    }
    Ok(a)
}

/// Marks it done (or not).
pub async fn set_done(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    done: bool,
    outcome: Option<&str>,
) -> SalesResult<Activity> {
    let outcome = text("outcome", outcome, 100)?;
    let n = sqlx::query(
        "UPDATE sales_activities SET done_at = CASE WHEN $2 THEN coalesce(done_at, now()) END, \
            outcome = coalesce($3, outcome), updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(done)
    .bind(&outcome)
    .execute(&mut *conn)
    .await?;
    if n.rows_affected() == 0 {
        return Err(SalesError::NotFound);
    }
    let a = get(&mut *conn, id).await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new(if done {
            "sales_activity.done"
        } else {
            "sales_activity.reopened"
        })
        .org(a.org_id)
        .target("sales_activity", id),
    )
    .await?;
    Ok(a)
}

pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> SalesResult<()> {
    let a = get(&mut *conn, id).await?;
    sqlx::query("DELETE FROM sales_activities WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("sales_activity.deleted")
            .org(a.org_id)
            .target("sales_activity", id)
            .details(json!({ "kind": a.kind, "subject": a.subject })),
    )
    .await?;
    if a.calendar_slot().is_some() {
        announce_meeting(conn, "sales.meeting.cancelled", &a, None).await?;
    }
    Ok(())
}

// ---- logging email ----

/// What logging a message did.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = SalesEmailLogged)]
pub struct Logged {
    /// Activities made (one per contact or lead matched).
    pub logged: usize,
    /// The addresses no contact or lead has.
    pub unmatched: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct Inbound {
    from_address: Option<String>,
    to_addresses: serde_json::Value,
    cc_addresses: serde_json::Value,
    subject: String,
    body_text: String,
    mailbox_address: String,
}

/// Files a message from a sales mailbox on each contact and open lead it's
/// from or to (other than the mailbox itself). Contacts' activities go on
/// their client's most recently changed open opportunity, if there is one.
/// Run in system scope (from the logging workflow).
pub async fn log_email(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    email: Uuid,
) -> SalesResult<Logged> {
    let m: Inbound = sqlx::query_as(
        "SELECT e.from_address, e.to_addresses, e.cc_addresses, e.subject, e.body_text, mb.address AS mailbox_address \
           FROM sd_inbound_emails e JOIN sd_mailboxes mb ON mb.id = e.mailbox_id WHERE e.id = $1",
    )
    .bind(email)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(SalesError::NotFound)?;
    let them = |v: &serde_json::Value| -> Vec<String> {
        v.as_array().map_or_default(|a| {
            a.iter()
                .filter_map(|x| x["address"].as_str().map(str::to_lowercase))
                .collect()
        })
    };
    let from = m.from_address.clone().map(|f| f.to_lowercase());
    let mut to = them(&m.to_addresses);
    to.extend(them(&m.cc_addresses));
    let mut addresses: Vec<(String, &str)> = Vec::new();
    if let Some(f) = &from {
        addresses.push((f.clone(), "in"));
    }
    for t in to {
        if !addresses.iter().any(|(a, _)| *a == t) {
            addresses.push((t, "out"));
        }
    }
    addresses.retain(|(a, _)| *a != m.mailbox_address);
    let subject = if m.subject.trim().is_empty() {
        "(no subject)".to_owned()
    } else {
        m.subject.chars().take(300).collect()
    };
    let body: String = huxley_mail_body(&m.body_text);
    let mut out = Logged::default();
    for (address, direction) in &addresses {
        let contacts: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT id, org_id FROM crm_contacts WHERE lower(email) = $1 AND archived_at IS NULL",
        )
        .bind(address)
        .fetch_all(&mut *conn)
        .await?;
        let leads: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT id, org_id FROM sales_leads WHERE lower(email) = $1 AND status IN ('new', 'working')",
        )
        .bind(address)
        .fetch_all(&mut *conn)
        .await?;
        if contacts.is_empty() && leads.is_empty() {
            out.unmatched.push(address.clone());
            continue;
        }
        for (contact, org) in contacts {
            let opportunity: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM sales_opportunities WHERE org_id = $1 AND status = 'open' \
                  ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(org)
            .fetch_optional(&mut *conn)
            .await?;
            out.logged += insert_email(
                &mut *conn,
                ctx,
                email,
                org,
                &subject,
                &body,
                direction,
                (None, opportunity, Some(contact)),
            )
            .await?;
        }
        for (lead, org) in leads {
            out.logged += insert_email(
                &mut *conn,
                ctx,
                email,
                org,
                &subject,
                &body,
                direction,
                (Some(lead), None, None),
            )
            .await?;
        }
    }
    sqlx::query(
        "UPDATE sd_inbound_emails SET outcome = 'logged', outcome_detail = $2, processed_at = now() WHERE id = $1",
    )
    .bind(email)
    .bind(format!("logged on {} record(s)", out.logged))
    .execute(&mut *conn)
    .await?;
    Ok(out)
}

/// The text kept from a logged email: the reply only, at most 20000 characters.
fn huxley_mail_body(text: &str) -> String {
    text.trim().chars().take(20000).collect()
}

#[allow(clippy::too_many_arguments)]
async fn insert_email(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    email: Uuid,
    org: Uuid,
    subject: &str,
    body: &str,
    direction: &str,
    (lead, opportunity, contact): (Option<Uuid>, Option<Uuid>, Option<Uuid>),
) -> SalesResult<usize> {
    let id = huxley_core::new_id();
    let made = sqlx::query(
        "INSERT INTO sales_activities (id, org_id, kind, subject, body, lead_id, opportunity_id, contact_id, \
            direction, email_id, done_at, created_by) \
         VALUES ($1, $2, 'email', $3, $4, $5, $6, $7, $8, $9, now(), $10) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(org)
    .bind(subject)
    .bind(body)
    .bind(lead)
    .bind(opportunity)
    .bind(contact)
    .bind(direction)
    .bind(email)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    Ok(usize::try_from(made.rows_affected()).unwrap_or(0))
}

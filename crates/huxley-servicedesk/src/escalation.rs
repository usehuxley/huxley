//! Support tiers and ticket escalation (sc-183, docs/servicedesk.md).
//!
//! An organization (usually the MSP, which owns the queues) keeps ordered
//! **support tiers**, each mapped to a queue and/or a team. A ticket uses
//! the tiers of the nearest organization at or above its own that has any.
//!
//! **Which tier a ticket is at:** the tier it was escalated to; else the
//! (lowest) tier its queue is mapped to; else none. Moving a ticket to
//! another queue by hand forgets the tier it was escalated to, so it
//! follows its queue again.
//!
//! **Escalating** moves it up one tier: to the tier above the one it's at,
//! or, at no tier, to the second tier (a ticket at no tier counts as being
//! at the first). It takes the new tier's queue (if it has one) and team
//! (or none), drops its assignee, and records why on the ticket's activity.
//! There's nothing above the top tier.
//!
//! People holding `ticket:escalate` escalate directly. Others who work the
//! ticket ask with an **escalation request** (one waiting per ticket),
//! which someone holding it approves (escalating it) or declines with a
//! note. Approvers hear about requests (those in the next tier's team or
//! queue, when any of them may approve; otherwise those who may whose role
//! is granted at the ticket's provider or below it), and requesters about
//! decisions, through notifications.
//!
//! A workflow's `core.ticket.escalate` step is keyed on the run's step
//! ([`claim_step`]): run again, it returns what it did the first time
//! rather than escalating a second time.
//!
//! Tier lookups read the configuration of the organizations above the
//! ticket, so callers run these in system scope after checking access.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_notify::{Notice, kinds};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::tickets::{self, Ticket};
use crate::{DeskError, DeskResult, text};

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct SupportTier {
    pub id: Uuid,
    /// The organization whose tiers these are (usually your MSP).
    pub org_id: Uuid,
    pub name: String,
    pub description: String,
    /// The queue escalated tickets go to.
    pub queue_id: Option<Uuid>,
    pub queue_name: Option<String>,
    /// The team escalated tickets are assigned to.
    pub team_id: Option<Uuid>,
    pub team_name: Option<String>,
    /// Its place, lowest (Tier 1) first.
    pub position: i32,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SupportTierInput {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// A queue of the tier's organization or one above it.
    #[serde(default)]
    pub queue_id: Option<Uuid>,
    #[serde(default)]
    pub team_id: Option<Uuid>,
    /// The version you read (updates only).
    #[serde(default)]
    pub version: Option<i32>,
}

const SELECT: &str = "SELECT s.id, s.org_id, s.name, s.description, s.queue_id, q.name AS queue_name, \
    s.team_id, tm.name AS team_name, s.position, s.version, s.created_at \
    FROM sd_support_tiers s \
    LEFT JOIN sd_queues q ON q.id = s.queue_id \
    LEFT JOIN teams tm ON tm.id = s.team_id";

/// Tiers visible in the transaction's scope (optionally one
/// organization's), in order.
pub async fn list(conn: &mut PgConnection, org_id: Option<Uuid>) -> DeskResult<Vec<SupportTier>> {
    let mut q = sqlx::QueryBuilder::<sqlx::Postgres>::new(SELECT);
    if let Some(org) = org_id {
        q.push(" WHERE s.org_id = ").push_bind(org);
    }
    q.push(" ORDER BY s.org_id, s.position, s.id");
    Ok(q.build_query_as().fetch_all(conn).await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> DeskResult<SupportTier> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE s.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(DeskError::NotFound)
}

/// The tiers a ticket of `org_id` uses: those of the nearest organization
/// at or above it that has any. System scope.
pub async fn for_org(conn: &mut PgConnection, org_id: Uuid) -> DeskResult<Vec<SupportTier>> {
    let owner: Option<Uuid> = sqlx::query_scalar(
        "SELECT o.id FROM organizations t JOIN organizations o ON t.path <@ o.path \
          WHERE t.id = $1 AND EXISTS (SELECT 1 FROM sd_support_tiers s WHERE s.org_id = o.id) \
          ORDER BY nlevel(o.path) DESC LIMIT 1",
    )
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await?;
    match owner {
        Some(owner) => list(conn, Some(owner)).await,
        None => Ok(Vec::new()),
    }
}

async fn validate(
    conn: &mut PgConnection,
    org_id: Uuid,
    input: &SupportTierInput,
) -> DeskResult<String> {
    let name = text("name", Some(&input.name), 100)?
        .ok_or_else(|| DeskError::invalid("name", "a tier needs a name"))?;
    if input.queue_id.is_none() && input.team_id.is_none() {
        return Err(DeskError::invalid(
            "queueId",
            "a tier needs a queue, a team or both",
        ));
    }
    if let Some(queue) = input.queue_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sd_queues q JOIN organizations o ON o.id = q.org_id \
               JOIN organizations t ON t.id = $2 \
              WHERE q.id = $1 AND q.archived_at IS NULL AND t.path <@ o.path)",
        )
        .bind(queue)
        .bind(org_id)
        .fetch_one(&mut *conn)
        .await?;
        if !ok {
            return Err(DeskError::invalid(
                "queueId",
                "a queue of this organization or one above it",
            ));
        }
    }
    if let Some(team) = input.team_id {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM teams WHERE id = $1)")
            .bind(team)
            .fetch_one(&mut *conn)
            .await?;
        if !ok {
            return Err(DeskError::invalid("teamId", "there's no such team"));
        }
    }
    Ok(name)
}

fn taken(e: sqlx::Error) -> DeskError {
    match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("sd_support_tiers_name") => {
            DeskError::invalid("name", "another tier there has this name")
        }
        _ => DeskError::Sqlx(e),
    }
}

/// Adds a tier above the organization's others.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    input: &SupportTierInput,
) -> DeskResult<SupportTier> {
    let name = validate(conn, org_id, input).await?;
    let description = text("description", input.description.as_deref(), 2000)?.unwrap_or_default();
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sd_support_tiers (id, org_id, name, description, queue_id, team_id, position) \
         VALUES ($1, $2, $3, $4, $5, $6, \
                 (SELECT coalesce(max(position) + 1, 0) FROM sd_support_tiers WHERE org_id = $2))",
    )
    .bind(id)
    .bind(org_id)
    .bind(&name)
    .bind(&description)
    .bind(input.queue_id)
    .bind(input.team_id)
    .execute(&mut *conn)
    .await
    .map_err(taken)?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("support_tier.created")
            .org(org_id)
            .target("support_tier", id)
            .details(json!({ "name": name, "queueId": input.queue_id, "teamId": input.team_id })),
    )
    .await?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &SupportTierInput,
) -> DeskResult<SupportTier> {
    let before = get(conn, id).await?;
    let name = validate(conn, before.org_id, input).await?;
    let description = text("description", input.description.as_deref(), 2000)?.unwrap_or_default();
    let changed = sqlx::query(
        "UPDATE sd_support_tiers SET name = $3, description = $4, queue_id = $5, team_id = $6, \
                version = version + 1 \
          WHERE id = $1 AND version = $2",
    )
    .bind(id)
    .bind(input.version.unwrap_or(-1))
    .bind(&name)
    .bind(&description)
    .bind(input.queue_id)
    .bind(input.team_id)
    .execute(&mut *conn)
    .await
    .map_err(taken)?
    .rows_affected();
    if changed == 0 {
        return Err(DeskError::VersionConflict);
    }
    audit::record(
        conn,
        ctx,
        AuditRecord::new("support_tier.updated")
            .org(before.org_id)
            .target("support_tier", id)
            .details(json!({
                "before": before.name, "after": name,
                "queueId": input.queue_id, "teamId": input.team_id,
            })),
    )
    .await?;
    get(conn, id).await
}

/// Deletes a tier. Tickets escalated to it follow their queue again.
pub async fn delete(conn: &mut PgConnection, ctx: &RequestContext, id: Uuid) -> DeskResult<()> {
    let tier = get(conn, id).await?;
    sqlx::query("DELETE FROM sd_support_tiers WHERE id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("support_tier.deleted")
            .org(tier.org_id)
            .target("support_tier", id)
            .details(json!({ "name": tier.name })),
    )
    .await?;
    Ok(())
}

/// Puts an organization's tiers in this order (lowest first): `ids` names
/// each of them once.
pub async fn reorder(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    org_id: Uuid,
    ids: &[Uuid],
) -> DeskResult<Vec<SupportTier>> {
    let current = list(conn, Some(org_id)).await?;
    let mut given = ids.to_vec();
    given.sort_unstable();
    given.dedup();
    let mut have: Vec<Uuid> = current.iter().map(|t| t.id).collect();
    have.sort_unstable();
    if given.len() != ids.len() || given != have {
        return Err(DeskError::invalid(
            "ids",
            "list each of the organization's tiers once",
        ));
    }
    for (position, id) in ids.iter().enumerate() {
        sqlx::query(
            "UPDATE sd_support_tiers SET position = $2, version = version + 1 \
              WHERE id = $1 AND position IS DISTINCT FROM $2",
        )
        .bind(id)
        .bind(i32::try_from(position).unwrap_or(i32::MAX))
        .execute(&mut *conn)
        .await?;
    }
    let after = list(conn, Some(org_id)).await?;
    audit::record(
        conn,
        ctx,
        AuditRecord::new("support_tier.reordered")
            .org(org_id)
            .details(json!({ "order": after.iter().map(|t| &t.name).collect::<Vec<_>>() })),
    )
    .await?;
    Ok(after)
}

/// A tier, briefly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SupportTierRef {
    pub id: Uuid,
    pub name: String,
    pub queue_name: Option<String>,
    pub team_name: Option<String>,
}

impl From<&SupportTier> for SupportTierRef {
    fn from(t: &SupportTier) -> Self {
        Self {
            id: t.id,
            name: t.name.clone(),
            queue_name: t.queue_name.clone(),
            team_name: t.team_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct EscalationRequest {
    pub id: Uuid,
    pub ticket_id: Uuid,
    pub reason: String,
    /// `pending`, `approved`, `declined` or `withdrawn`.
    pub status: String,
    pub requested_by: Option<Uuid>,
    pub requested_by_name: Option<String>,
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_note: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const SELECT_REQUEST: &str = "SELECT r.id, r.ticket_id, r.reason, r.status, r.requested_by, \
    ru.display_name AS requested_by_name, r.decided_by, du.display_name AS decided_by_name, \
    r.decided_at, r.decision_note, r.created_at \
    FROM sd_escalation_requests r \
    LEFT JOIN users ru ON ru.id = r.requested_by \
    LEFT JOIN users du ON du.id = r.decided_by";

async fn request_by_id(conn: &mut PgConnection, id: Uuid) -> DeskResult<EscalationRequest> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_REQUEST} WHERE r.id = $1"
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(DeskError::NotFound)
}

/// The request waiting on a ticket, if there is one.
pub async fn pending(
    conn: &mut PgConnection,
    ticket_id: Uuid,
) -> DeskResult<Option<EscalationRequest>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_REQUEST} WHERE r.ticket_id = $1 AND r.status = 'pending'"
    )))
    .bind(ticket_id)
    .fetch_optional(conn)
    .await?)
}

/// A ticket's escalation requests, newest first.
pub async fn requests(
    conn: &mut PgConnection,
    ticket_id: Uuid,
) -> DeskResult<Vec<EscalationRequest>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT_REQUEST} WHERE r.ticket_id = $1 ORDER BY r.created_at DESC, r.id DESC"
    )))
    .bind(ticket_id)
    .fetch_all(conn)
    .await?)
}

/// Where a ticket stands: its tiers, the one it's at, and the next.
struct Ladder {
    tiers: Vec<SupportTier>,
    current: Option<usize>,
}

impl Ladder {
    fn at(&self) -> Option<&SupportTier> {
        self.current.map(|i| &self.tiers[i])
    }

    /// The tier escalating goes to: the one above the current, or the
    /// second at no tier.
    fn next(&self) -> Option<&SupportTier> {
        self.tiers.get(self.current.map_or(1, |i| i + 1))
    }

    /// The next tier, or why there isn't one.
    fn require_next(&self) -> DeskResult<&SupportTier> {
        if self.tiers.is_empty() {
            return Err(DeskError::invalid(
                "tier",
                "no support tiers are set up for this ticket's organization",
            ));
        }
        self.next().ok_or_else(|| {
            DeskError::invalid(
                "tier",
                match self.at() {
                    Some(t) => format!("it's at the top support tier ({})", t.name),
                    None => "there's no tier above the first".to_owned(),
                },
            )
        })
    }
}

struct Row {
    org_id: Uuid,
    closed: bool,
}

/// The ticket's row (locked, when `lock`) and its ladder.
async fn ladder(conn: &mut PgConnection, ticket_id: Uuid, lock: bool) -> DeskResult<(Row, Ladder)> {
    let sql = if lock {
        "SELECT org_id, tier_id, queue_id, closed_at IS NOT NULL FROM sd_tickets WHERE id = $1 FOR UPDATE"
    } else {
        "SELECT org_id, tier_id, queue_id, closed_at IS NOT NULL FROM sd_tickets WHERE id = $1"
    };
    let (org_id, tier_id, queue_id, closed): (Uuid, Option<Uuid>, Option<Uuid>, bool) =
        sqlx::query_as(sql)
            .bind(ticket_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or(DeskError::NotFound)?;
    let tiers = for_org(conn, org_id).await?;
    let current = tier_id
        .and_then(|id| tiers.iter().position(|t| t.id == id))
        .or_else(|| queue_id.and_then(|q| tiers.iter().position(|t| t.queue_id == Some(q))));
    Ok((Row { org_id, closed }, Ladder { tiers, current }))
}

/// A ticket's escalation, as its page shows it.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EscalationState {
    /// Support tiers apply to it (they're set up at its organization or
    /// above).
    pub has_tiers: bool,
    /// The tiers that apply to it, lowest first.
    pub tiers: Vec<SupportTierRef>,
    /// The tier it's at.
    pub tier: Option<SupportTierRef>,
    /// Where escalating takes it: none at the top tier, without tiers, or
    /// once it's closed.
    pub next: Option<SupportTierRef>,
    /// The request waiting on it.
    pub pending: Option<EscalationRequest>,
    /// You may escalate it, and approve or decline requests
    /// (`ticket:escalate`).
    pub can_escalate: bool,
    /// You may ask for it to be escalated (`ticket:write`).
    pub can_request: bool,
}

/// Where a ticket stands. `can_escalate` and `can_request` are for the
/// caller to fill in.
pub async fn state(conn: &mut PgConnection, ticket_id: Uuid) -> DeskResult<EscalationState> {
    let (row, ladder) = ladder(conn, ticket_id, false).await?;
    Ok(EscalationState {
        has_tiers: !ladder.tiers.is_empty(),
        tiers: ladder.tiers.iter().map(SupportTierRef::from).collect(),
        tier: ladder.at().map(SupportTierRef::from),
        next: if row.closed {
            None
        } else {
            ladder.next().map(SupportTierRef::from)
        },
        pending: pending(conn, ticket_id).await?,
        can_escalate: false,
        can_request: false,
    })
}

async fn name_of(conn: &mut PgConnection, user: Option<Uuid>) -> DeskResult<String> {
    let name: Option<String> = match user {
        Some(id) => {
            sqlx::query_scalar("SELECT display_name FROM users WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut *conn)
                .await?
        }
        None => None,
    };
    Ok(name.unwrap_or_else(|| "A workflow".into()))
}

async fn tell(
    conn: &mut PgConnection,
    user_id: Uuid,
    kind: &'static str,
    title: &str,
    body: &str,
    ticket: Uuid,
) -> DeskResult<()> {
    let link = format!("/tickets/{ticket}");
    huxley_notify::notify(
        conn,
        Notice {
            user_id,
            kind,
            title,
            body,
            link: Some(&link),
        },
    )
    .await
    .map_err(|e| match e {
        huxley_notify::NotifyError::Db(e) => DeskError::Sqlx(e),
        other => DeskError::invalid("notification", other.to_string()),
    })?;
    Ok(())
}

fn closed_error(row: &Row) -> DeskResult<()> {
    if row.closed {
        Err(DeskError::invalid(
            "ticket",
            "a closed ticket can't be escalated",
        ))
    } else {
        Ok(())
    }
}

/// Escalates a ticket one tier (the module docs say where), recording
/// `reason`. A request waiting on it is approved by this, with `note`, and
/// its requester told.
pub async fn escalate(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ticket_id: Uuid,
    reason: Option<&str>,
    note: Option<&str>,
) -> DeskResult<Ticket> {
    let reason = text("reason", reason, 2000)?;
    let note = text("note", note, 2000)?;
    let (row, ladder) = ladder(conn, ticket_id, true).await?;
    closed_error(&row)?;
    let to = ladder.require_next()?.clone();
    let from = ladder.at().cloned();
    let waiting = pending(conn, ticket_id).await?;
    // Without a reason of its own, the request's.
    let reason = reason.or_else(|| waiting.as_ref().map(|r| r.reason.clone()));
    let before = tickets::get(conn, ticket_id).await?;
    sqlx::query(
        "UPDATE sd_tickets SET tier_id = $2, queue_id = coalesce($3, queue_id), assignee_team_id = $4, \
                assignee_user_id = NULL, version = version + 1, updated_at = now() \
          WHERE id = $1",
    )
    .bind(ticket_id)
    .bind(to.id)
    .bind(to.queue_id)
    .bind(to.team_id)
    .execute(&mut *conn)
    .await?;
    crate::sla::sync(conn, ticket_id).await?;
    let after = tickets::get(conn, ticket_id).await?;
    tickets::record(
        conn,
        ctx,
        &after,
        "escalated",
        json!({
            "from": from.as_ref().map(|t| &t.name),
            "to": to.name,
            "fromTierId": from.as_ref().map(|t| t.id),
            "toTierId": to.id,
            "reason": reason,
            "queue": { "from": before.queue_name, "to": after.queue_name },
            "team": { "from": before.assignee_team_name, "to": after.assignee_team_name },
            "assignee": { "from": before.assignee_user_name, "to": Option::<String>::None },
            "request": waiting.as_ref().map(|r| r.id),
            "note": note,
        }),
    )
    .await?;
    if let Some(request) = waiting {
        sqlx::query(
            "UPDATE sd_escalation_requests SET status = 'approved', decided_by = $2, decided_at = now(), \
                    decision_note = $3 \
              WHERE id = $1",
        )
        .bind(request.id)
        .bind(ctx.actor.id())
        .bind(&note)
        .execute(&mut *conn)
        .await?;
        if let Some(requester) = request.requested_by
            && Some(requester) != ctx.actor.id()
        {
            let by = name_of(conn, ctx.actor.id()).await?;
            let title = format!("{} was escalated to {}", after.reference, to.name);
            let body = match &note {
                Some(n) => format!("{by} approved your request: {n}"),
                None => format!("{by} approved your request."),
            };
            tell(
                conn,
                requester,
                kinds::TICKET_ESCALATION_DECIDED,
                &title,
                &body,
                ticket_id,
            )
            .await?;
        }
    }
    Ok(after)
}

/// Claims a workflow step's escalation (`core.ticket.escalate`), keyed on
/// the run's step, so that a step that runs again (its worker died after
/// committing, or a retry policy) doesn't move the ticket up a second tier.
/// `None` the first time: escalate, then [`remember_step`] the output, in
/// the same transaction. Otherwise what the step returned the first time.
/// Another worker running the same step meanwhile waits here for the first.
pub async fn claim_step(
    conn: &mut PgConnection,
    run_id: Uuid,
    step_key: &str,
    ticket_id: Uuid,
) -> DeskResult<Option<serde_json::Value>> {
    let claimed = sqlx::query(
        "INSERT INTO sd_escalation_steps (run_id, step_key, ticket_id, org_id) \
         SELECT $1, $2, id, org_id FROM sd_tickets WHERE id = $3 \
         ON CONFLICT (run_id, step_key) DO NOTHING",
    )
    .bind(run_id)
    .bind(step_key)
    .bind(ticket_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if claimed == 1 {
        return Ok(None);
    }
    let first: Option<Option<serde_json::Value>> = sqlx::query_scalar(
        "SELECT output FROM sd_escalation_steps WHERE run_id = $1 AND step_key = $2",
    )
    .bind(run_id)
    .bind(step_key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(first.flatten())
}

/// Records what a claimed step returned (see [`claim_step`]).
pub async fn remember_step(
    conn: &mut PgConnection,
    run_id: Uuid,
    step_key: &str,
    output: &serde_json::Value,
) -> DeskResult<()> {
    sqlx::query("UPDATE sd_escalation_steps SET output = $3 WHERE run_id = $1 AND step_key = $2")
        .bind(run_id)
        .bind(step_key)
        .bind(output)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Who hears about an escalation request: of `approvers` (everyone who may
/// approve it, from `huxley_authz::holders`), those closest to the next
/// tier's work; when none of them are, those whose role is granted at the
/// ticket's provider (the provider that owns its client, or the provider
/// itself for its own tickets) or below it, not everyone above.
#[derive(Debug, Clone, Default)]
pub struct Approvers {
    /// Everyone who may approve.
    pub all: Vec<Uuid>,
    /// Those of them granted it at the ticket's provider or below.
    pub provider: Vec<Uuid>,
}

/// Of the people who may approve, those closest to the work: in the next
/// tier's team, or members of its queue (in person or through a team).
/// Those at the ticket's provider when none are.
async fn closest(
    conn: &mut PgConnection,
    to: &SupportTier,
    holders: &Approvers,
) -> DeskResult<Vec<Uuid>> {
    let near: Vec<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM team_members WHERE team_id = $1 \
         UNION SELECT user_id FROM sd_queue_members WHERE queue_id = $2 AND user_id IS NOT NULL \
         UNION SELECT tm.user_id FROM sd_queue_members m JOIN team_members tm ON tm.team_id = m.team_id \
                WHERE m.queue_id = $2",
    )
    .bind(to.team_id)
    .bind(to.queue_id)
    .fetch_all(conn)
    .await?;
    let narrowed: Vec<Uuid> = holders
        .all
        .iter()
        .copied()
        .filter(|h| near.contains(h))
        .collect();
    Ok(if narrowed.is_empty() {
        holders.provider.clone()
    } else {
        narrowed
    })
}

/// Asks for a ticket to be escalated, telling those of `approvers` (the
/// people who may) closest to the next tier's work, other than the asker.
pub async fn request(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ticket_id: Uuid,
    reason: &str,
    approvers: &Approvers,
) -> DeskResult<EscalationRequest> {
    let reason = text("reason", Some(reason), 2000)?
        .ok_or_else(|| DeskError::invalid("reason", "say why it needs escalating"))?;
    let (row, ladder) = ladder(conn, ticket_id, true).await?;
    closed_error(&row)?;
    let to = ladder.require_next()?.clone();
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO sd_escalation_requests (id, ticket_id, org_id, requested_by, reason) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(ticket_id)
    .bind(row.org_id)
    .bind(ctx.actor.id())
    .bind(&reason)
    .execute(&mut *conn)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("sd_escalation_requests_pending") => {
            DeskError::invalid(
                "ticket",
                "an escalation request is already waiting on this ticket",
            )
        }
        _ => DeskError::Sqlx(e),
    })?;
    let ticket = tickets::get(conn, ticket_id).await?;
    tickets::record(
        conn,
        ctx,
        &ticket,
        "escalation_requested",
        json!({ "request": id, "reason": reason, "to": to.name, "toTierId": to.id }),
    )
    .await?;
    let by = name_of(conn, ctx.actor.id()).await?;
    let title = format!("Escalation requested on {}", ticket.reference);
    let body = format!(
        "{by} asks to escalate “{}” to {}: {reason}",
        ticket.title, to.name
    );
    let others = |list: &[Uuid]| -> Vec<Uuid> {
        list.iter()
            .copied()
            .filter(|a| Some(*a) != ctx.actor.id())
            .collect()
    };
    let approvers = Approvers {
        all: others(&approvers.all),
        provider: others(&approvers.provider),
    };
    for approver in closest(conn, &to, &approvers).await? {
        tell(
            conn,
            approver,
            kinds::TICKET_ESCALATION_REQUESTED,
            &title,
            &body,
            ticket_id,
        )
        .await?;
    }
    request_by_id(conn, id).await
}

async fn waiting(conn: &mut PgConnection, ticket_id: Uuid) -> DeskResult<EscalationRequest> {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM sd_tickets WHERE id = $1 FOR UPDATE")
        .bind(ticket_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(DeskError::NotFound)?;
    pending(conn, ticket_id).await?.ok_or_else(|| {
        DeskError::invalid("ticket", "no escalation request is waiting on this ticket")
    })
}

/// Approves the request waiting on a ticket: escalates it.
pub async fn approve(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ticket_id: Uuid,
    note: Option<&str>,
) -> DeskResult<Ticket> {
    waiting(conn, ticket_id).await?;
    escalate(conn, ctx, ticket_id, None, note).await
}

/// Declines the request waiting on a ticket, saying why.
pub async fn decline(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ticket_id: Uuid,
    note: &str,
) -> DeskResult<EscalationRequest> {
    let note = text("note", Some(note), 2000)?
        .ok_or_else(|| DeskError::invalid("note", "say why it's declined"))?;
    let request = waiting(conn, ticket_id).await?;
    sqlx::query(
        "UPDATE sd_escalation_requests SET status = 'declined', decided_by = $2, decided_at = now(), \
                decision_note = $3 \
          WHERE id = $1",
    )
    .bind(request.id)
    .bind(ctx.actor.id())
    .bind(&note)
    .execute(&mut *conn)
    .await?;
    let ticket = tickets::get(conn, ticket_id).await?;
    tickets::record(
        conn,
        ctx,
        &ticket,
        "escalation_declined",
        json!({ "request": request.id, "note": note }),
    )
    .await?;
    if let Some(requester) = request.requested_by
        && Some(requester) != ctx.actor.id()
    {
        let by = name_of(conn, ctx.actor.id()).await?;
        tell(
            conn,
            requester,
            kinds::TICKET_ESCALATION_DECIDED,
            &format!("Escalation of {} declined", ticket.reference),
            &format!("{by} declined your request: {note}"),
            ticket_id,
        )
        .await?;
    }
    request_by_id(conn, request.id).await
}

/// Withdraws the request waiting on a ticket: only whoever asked may.
pub async fn withdraw(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    ticket_id: Uuid,
) -> DeskResult<EscalationRequest> {
    let request = waiting(conn, ticket_id).await?;
    if request.requested_by.is_none() || request.requested_by != ctx.actor.id() {
        return Err(DeskError::invalid(
            "ticket",
            "only whoever asked can withdraw the request",
        ));
    }
    sqlx::query(
        "UPDATE sd_escalation_requests SET status = 'withdrawn', decided_by = $2, decided_at = now() \
          WHERE id = $1",
    )
    .bind(request.id)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    let ticket = tickets::get(conn, ticket_id).await?;
    tickets::record(
        conn,
        ctx,
        &ticket,
        "escalation_withdrawn",
        json!({ "request": request.id }),
    )
    .await?;
    request_by_id(conn, request.id).await
}

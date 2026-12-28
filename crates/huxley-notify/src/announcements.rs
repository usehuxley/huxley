//! Announcements (ADR-135): notifications staff send by hand.
//!
//! An announcement goes to staff (everyone, teams, role holders or chosen
//! people) as an ordinary notification of kind
//! [`kinds::ANNOUNCEMENT`](crate::kinds::ANNOUNCEMENT), and to client
//! contacts as a portal notification (with a banner in the portal until it's
//! read, dismissed or expires). Recipients are resolved when it's sent, in
//! the sender's transaction.
//!
//! Channels: staff get it in the app unless they turned announcements off,
//! and by email when the sender asked for email and they haven't turned
//! announcement emails off. Critical announcements ignore both preferences.
//! Portal accounts are emailed when the sender asks (active accounts only)
//! unless they turned announcement emails off ([`portal_email`]); critical
//! announcements are emailed regardless. Each email carries a manage link
//! and a `List-Unsubscribe` header.
//!
//! Scope: callers pass the client organizations the sender may reach
//! (where they hold `notification:send` and the portal is on). Every client
//! recipient comes from those, so a sender can't reach another provider's
//! clients, and row-level security on the portal copies checks it again.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{NotifyError, NotifyResult, kinds, portal_email};

/// Longest staff notification text: the full announcement is a click away.
const EXCERPT_CHARS: usize = 500;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
#[schema(as = AnnouncementSeverity)]
pub enum Severity {
    #[default]
    Info,
    Warning,
    /// Ignores recipients' notification preferences.
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
}

/// Staff to reach. Anyone matching any of these.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StaffAudience {
    /// Every active person.
    #[serde(default)]
    pub everyone: bool,
    /// Members of these teams.
    #[serde(default)]
    pub teams: Vec<Uuid>,
    /// People holding these roles (directly or through a team), anywhere.
    #[serde(default)]
    pub roles: Vec<Uuid>,
    /// These people.
    #[serde(default)]
    pub users: Vec<Uuid>,
}

impl StaffAudience {
    fn is_empty(&self) -> bool {
        !self.everyone && self.teams.is_empty() && self.roles.is_empty() && self.users.is_empty()
    }
}

/// Client contacts to reach, through the portal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientAudience {
    /// Every client the sender may reach.
    #[serde(default)]
    pub all: bool,
    /// These client organizations (and their sub-organizations).
    #[serde(default)]
    pub orgs: Vec<Uuid>,
    /// Only their client admins.
    #[serde(default)]
    pub admins_only: bool,
}

impl ClientAudience {
    fn is_empty(&self) -> bool {
        !self.all && self.orgs.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Audience {
    #[serde(default)]
    pub staff: Option<StaffAudience>,
    #[serde(default)]
    pub clients: Option<ClientAudience>,
}

impl Audience {
    /// The staff part, if it names anyone.
    pub fn staff(&self) -> Option<&StaffAudience> {
        self.staff.as_ref().filter(|s| !s.is_empty())
    }

    /// The client part, if it names anyone.
    pub fn clients(&self) -> Option<&ClientAudience> {
        self.clients.as_ref().filter(|c| !c.is_empty())
    }
}

/// What to send.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewAnnouncement {
    pub title: String,
    /// Markdown.
    #[serde(default)]
    pub body: String,
    /// A path in the app (the staff app for staff, the portal for clients)
    /// or an `https://` address.
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub severity: Severity,
    /// Also email it.
    #[serde(default)]
    pub email: bool,
    /// When the portal banner stops showing.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub audience: Audience,
}

/// A sent announcement.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Announcement {
    pub id: Uuid,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    pub severity: Severity,
    pub email: bool,
    #[schema(value_type = Audience)]
    pub audience: serde_json::Value,
    pub staff_recipients: i32,
    pub client_recipients: i32,
    pub staff_reads: i32,
    pub client_reads: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub sent_by: Option<Uuid>,
    pub sent_by_name: Option<String>,
    /// The workflow whose `core.announce` step sent it.
    pub workflow_id: Option<Uuid>,
    pub workflow_name: Option<String>,
    pub run_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// The workflow run sending an announcement (`core.announce`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentByRun {
    pub workflow_id: Option<Uuid>,
    pub run_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    title: String,
    body: String,
    link: Option<String>,
    severity: Severity,
    email: bool,
    audience: serde_json::Value,
    staff_recipients: i32,
    client_recipients: i32,
    staff_reads: i32,
    client_reads: i32,
    expires_at: Option<OffsetDateTime>,
    sent_by: Option<Uuid>,
    sent_by_name: Option<String>,
    workflow_id: Option<Uuid>,
    workflow_name: Option<String>,
    run_id: Option<Uuid>,
    created_at: OffsetDateTime,
}

impl From<Row> for Announcement {
    fn from(r: Row) -> Self {
        Self {
            id: r.id,
            title: r.title,
            body: r.body,
            link: r.link,
            severity: r.severity,
            email: r.email,
            audience: r.audience,
            staff_recipients: r.staff_recipients,
            client_recipients: r.client_recipients,
            staff_reads: r.staff_reads,
            client_reads: r.client_reads,
            expires_at: r.expires_at,
            sent_by: r.sent_by,
            sent_by_name: r.sent_by_name,
            workflow_id: r.workflow_id,
            workflow_name: r.workflow_name,
            run_id: r.run_id,
            created_at: r.created_at,
        }
    }
}

const SELECT: &str = "SELECT a.id, a.title, a.body, a.link, a.severity, a.email, a.audience, \
        a.staff_recipients, a.client_recipients, a.staff_reads, a.client_reads, a.expires_at, \
        a.sent_by, u.display_name AS sent_by_name, a.workflow_id, w.name AS workflow_name, \
        a.run_id, a.created_at \
   FROM announcements a LEFT JOIN users u ON u.id = a.sent_by \
   LEFT JOIN workflows w ON w.id = a.workflow_id";

fn invalid(field: &'static str, message: impl Into<String>) -> NotifyError {
    NotifyError::Invalid {
        field,
        message: message.into(),
    }
}

fn validate(new: &NewAnnouncement) -> NotifyResult<()> {
    let title = new.title.trim();
    if title.is_empty() {
        return Err(invalid("title", "a title is required"));
    }
    if title.chars().count() > 200 {
        return Err(invalid("title", "at most 200 characters"));
    }
    if new.body.chars().count() > 20_000 {
        return Err(invalid("body", "at most 20,000 characters"));
    }
    if let Some(link) = new.link.as_deref().map(str::trim).filter(|l| !l.is_empty())
        && (link.len() > 2000
            || !(link.starts_with("https://")
                || (link.starts_with('/') && !link.starts_with("//"))))
    {
        return Err(invalid(
            "link",
            "a path such as /tickets, or an https:// address",
        ));
    }
    if new.audience.staff().is_none() && new.audience.clients().is_none() {
        return Err(invalid("audience", "choose who it goes to"));
    }
    if let Some(at) = new.expires_at
        && at <= OffsetDateTime::now_utc()
    {
        return Err(invalid("expiresAt", "must be in the future"));
    }
    Ok(())
}

/// The active people `audience` names.
pub async fn staff_recipients(
    conn: &mut PgConnection,
    audience: &StaffAudience,
) -> NotifyResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT u.id FROM users u \
          WHERE u.status = 'active' AND u.kind = 'human' AND ( \
                $1 OR u.id = ANY($2) \
             OR EXISTS (SELECT 1 FROM team_members tm WHERE tm.user_id = u.id AND tm.team_id = ANY($3)) \
             OR EXISTS (SELECT 1 FROM role_assignments ra \
                          LEFT JOIN team_members tm ON tm.team_id = ra.team_id \
                         WHERE ra.role_id = ANY($4) AND (ra.user_id = u.id OR tm.user_id = u.id))) \
          ORDER BY u.id",
    )
    .bind(audience.everyone)
    .bind(&audience.users)
    .bind(&audience.teams)
    .bind(&audience.roles)
    .fetch_all(conn)
    .await?)
}

/// A portal account an announcement reaches.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ClientRecipient {
    pub account_id: Uuid,
    pub org_id: Uuid,
    /// Signed in at least once (invited accounts see it when they do, but
    /// aren't emailed).
    pub active: bool,
}

/// The portal accounts `audience` names, among the organizations in
/// `allowed`. A chosen organization outside `allowed` is an error.
pub async fn client_recipients(
    conn: &mut PgConnection,
    audience: &ClientAudience,
    allowed: &[Uuid],
) -> NotifyResult<Vec<ClientRecipient>> {
    if let Some(org) = audience.orgs.iter().find(|o| !allowed.contains(o)) {
        return Err(NotifyError::OrgNotAllowed(*org));
    }
    Ok(sqlx::query_as(
        "SELECT a.id AS account_id, a.org_id, a.status = 'active' AS active \
           FROM portal_accounts a JOIN organizations o ON o.id = a.org_id \
          WHERE a.status IN ('invited', 'active') AND o.status = 'active' \
            AND a.org_id = ANY($1) \
            AND ($2 OR EXISTS (SELECT 1 FROM organizations t \
                                WHERE t.id = ANY($3) AND o.path <@ t.path)) \
            AND (NOT $4 OR a.role = 'client_admin') \
          ORDER BY a.id",
    )
    .bind(allowed)
    .bind(audience.all)
    .bind(&audience.orgs)
    .bind(audience.admins_only)
    .fetch_all(conn)
    .await?)
}

fn excerpt(body: &str) -> String {
    let body = body.trim();
    if body.chars().count() <= EXCERPT_CHARS {
        return body.to_owned();
    }
    let mut out: String = body.chars().take(EXCERPT_CHARS).collect();
    out.push('…');
    out
}

/// Sends an announcement: resolves its recipients and records their
/// copies, in the caller's transaction. `allowed_client_orgs` are the
/// client organizations the sender may reach; checking that they may send
/// to staff is the caller's job.
pub async fn send(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    new: &NewAnnouncement,
    allowed_client_orgs: &[Uuid],
) -> NotifyResult<Announcement> {
    send_as(conn, ctx, new, allowed_client_orgs, None).await
}

/// Sends an announcement for a workflow run (`core.announce`), as
/// [`send`] does. `allowed_client_orgs` are the client organizations the
/// run may reach (its organization and those below it).
pub async fn send_from_run(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    new: &NewAnnouncement,
    allowed_client_orgs: &[Uuid],
    run: SentByRun,
) -> NotifyResult<Announcement> {
    send_as(conn, ctx, new, allowed_client_orgs, Some(run)).await
}

async fn send_as(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    new: &NewAnnouncement,
    allowed_client_orgs: &[Uuid],
    run: Option<SentByRun>,
) -> NotifyResult<Announcement> {
    validate(new)?;
    let staff = match new.audience.staff() {
        Some(a) => staff_recipients(&mut *conn, a).await?,
        None => Vec::new(),
    };
    let clients = match new.audience.clients() {
        Some(a) => client_recipients(&mut *conn, a, allowed_client_orgs).await?,
        None => Vec::new(),
    };
    let mut client_orgs: Vec<Uuid> = clients.iter().map(|c| c.org_id).collect();
    if let Some(a) = new.audience.clients() {
        client_orgs.extend(&a.orgs);
    }
    client_orgs.sort_unstable();
    client_orgs.dedup();

    let id = huxley_core::new_id();
    let title = new.title.trim();
    let link = new.link.as_deref().map(str::trim).filter(|l| !l.is_empty());
    let audience = serde_json::to_value(&new.audience).unwrap_or_default();
    sqlx::query(
        "INSERT INTO announcements (id, title, body, link, severity, email, audience, client_org_ids, \
                                    expires_at, sent_by, workflow_id, run_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(title)
    .bind(&new.body)
    .bind(link)
    .bind(new.severity.as_str())
    .bind(new.email)
    .bind(&audience)
    .bind(&client_orgs)
    .bind(new.expires_at)
    .bind(ctx.actor.id())
    .bind(run.and_then(|r| r.workflow_id))
    .bind(run.map(|r| r.run_id))
    .execute(&mut *conn)
    .await?;

    let staff_sent = deliver_to_staff(&mut *conn, id, new, title, &staff).await?;
    let client_sent = deliver_to_clients(&mut *conn, id, new.email, new.severity, &clients).await?;
    sqlx::query(
        "UPDATE announcements SET staff_recipients = $2, client_recipients = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(i32::try_from(staff_sent).unwrap_or(i32::MAX))
    .bind(i32::try_from(client_sent).unwrap_or(i32::MAX))
    .execute(&mut *conn)
    .await?;

    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("announcement.sent")
            .target("announcement", id)
            .details(json!({
                "title": title,
                "severity": new.severity.as_str(),
                "email": new.email,
                "audience": audience,
                "staffRecipients": staff_sent,
                "clientRecipients": client_sent,
                "runId": run.map(|r| r.run_id),
            })),
    )
    .await
    .map_err(|e| NotifyError::Db(sqlx::Error::Protocol(e.to_string())))?;
    // For workflows (sc-333). `runId` is set when a workflow sent it, so a
    // workflow on this event can skip its own.
    huxley_db::outbox::emit(
        &mut *conn,
        huxley_db::outbox::DomainEvent {
            event_type: "announcement.sent",
            org_id: None,
            subject_type: "announcement",
            subject_id: id,
            payload: json!({
                "announcementId": id, "title": title, "severity": new.severity.as_str(),
                "email": new.email, "staffRecipients": staff_sent,
                "clientRecipients": client_sent, "clientOrgIds": client_orgs,
                "runId": run.map(|r| r.run_id), "link": format!("/notifications/announcements/{id}"),
            }),
        },
    )
    .await
    .map_err(|e| NotifyError::Db(sqlx::Error::Protocol(e.to_string())))?;
    get(conn, id).await
}

/// Records staff copies as notifications. Returns how many.
async fn deliver_to_staff(
    conn: &mut PgConnection,
    id: Uuid,
    new: &NewAnnouncement,
    title: &str,
    users: &[Uuid],
) -> NotifyResult<usize> {
    if users.is_empty() {
        return Ok(0);
    }
    let kind = kinds::get(kinds::ANNOUNCEMENT).expect("registered kind");
    let prefs: Vec<(Uuid, bool, bool)> = sqlx::query_as(
        "SELECT user_id, in_app, email FROM notification_preferences WHERE kind = $1 AND user_id = ANY($2)",
    )
    .bind(kind.key)
    .bind(users)
    .fetch_all(&mut *conn)
    .await?;
    let critical = new.severity == Severity::Critical;
    let (mut ids, mut to, mut in_apps, mut emails) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for user in users {
        let (in_app, email) = prefs
            .iter()
            .find(|p| p.0 == *user)
            .map_or((kind.in_app, kind.email), |p| (p.1, p.2));
        let in_app = in_app || critical;
        let email = new.email && (email || critical);
        if !in_app && !email {
            continue;
        }
        ids.push(huxley_core::new_id());
        to.push(*user);
        in_apps.push(in_app);
        emails.push(if email { "pending" } else { "skipped" });
    }
    let link = format!("/notifications/announcements/{id}");
    sqlx::query(
        "INSERT INTO notifications (id, user_id, kind, title, body, link, in_app, email_status, \
                                    email_next_at, announcement_id) \
         SELECT n.id, n.user_id, $5, $6, $7, $8, n.in_app, n.email::notification_email_status, \
                CASE WHEN n.email = 'pending' THEN now() END, $9 \
           FROM unnest($1::uuid[], $2::uuid[], $3::boolean[], $4::text[]) AS n (id, user_id, in_app, email)",
    )
    .bind(&ids)
    .bind(&to)
    .bind(&in_apps)
    .bind(&emails)
    .bind(kind.key)
    .bind(title)
    .bind(excerpt(&new.body))
    .bind(&link)
    .bind(id)
    .execute(&mut *conn)
    .await?;
    let signalled: Vec<Uuid> = to
        .iter()
        .zip(&in_apps)
        .filter(|(_, in_app)| **in_app)
        .map(|(u, _)| *u)
        .collect();
    sqlx::query("SELECT pg_notify($1, u::text) FROM unnest($2::uuid[]) AS u")
        .bind(crate::CHANNEL)
        .bind(&signalled)
        .execute(&mut *conn)
        .await?;
    Ok(ids.len())
}

/// Records portal copies. Returns how many. Active accounts are emailed
/// when `email` is asked for, unless they turned announcement emails off
/// (critical ones ignore that, as for staff).
async fn deliver_to_clients(
    conn: &mut PgConnection,
    id: Uuid,
    email: bool,
    severity: Severity,
    clients: &[ClientRecipient],
) -> NotifyResult<usize> {
    if clients.is_empty() {
        return Ok(0);
    }
    let accounts: Vec<Uuid> = clients.iter().map(|c| c.account_id).collect();
    let orgs: Vec<Uuid> = clients.iter().map(|c| c.org_id).collect();
    let opted_out = if email && severity != Severity::Critical {
        portal_email::opted_out(&mut *conn, &accounts, portal_email::ANNOUNCEMENTS).await?
    } else {
        Vec::new()
    };
    let emailed: Vec<bool> = clients
        .iter()
        .map(|c| email && c.active && !opted_out.contains(&c.account_id))
        .collect();
    let done = sqlx::query(
        "INSERT INTO portal_announcements (announcement_id, account_id, org_id, email_status, email_next_at) \
         SELECT $1, c.account_id, c.org_id, \
                CASE WHEN c.emailed THEN 'pending' ELSE 'skipped' END::notification_email_status, \
                CASE WHEN c.emailed THEN now() END \
           FROM unnest($2::uuid[], $3::uuid[], $4::boolean[]) AS c (account_id, org_id, emailed)",
    )
    .bind(id)
    .bind(&accounts)
    .bind(&orgs)
    .bind(&emailed)
    .execute(conn)
    .await?
    .rows_affected();
    Ok(usize::try_from(done).unwrap_or(usize::MAX))
}

/// One announcement, if the caller's scope covers it.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> NotifyResult<Announcement> {
    let row: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE a.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?;
    row.map(Announcement::from).ok_or(NotifyError::NotFound)
}

/// Sent announcements the caller's scope covers, newest first, before
/// `before` if given. Returns up to `limit + 1`.
pub async fn list(
    conn: &mut PgConnection,
    before: Option<Uuid>,
    limit: u32,
) -> NotifyResult<Vec<Announcement>> {
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR a.id < $1) ORDER BY a.id DESC LIMIT $2"
    )))
    .bind(before)
    .bind(i64::from(limit) + 1)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(Announcement::from).collect())
}

/// Ends the portal banner now.
pub async fn expire(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> NotifyResult<Announcement> {
    let found = sqlx::query(
        "UPDATE announcements SET expires_at = now() \
          WHERE id = $1 AND (expires_at IS NULL OR expires_at > now())",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    let announcement = get(&mut *conn, id).await?;
    if found > 0 {
        audit::record(
            conn,
            ctx,
            AuditRecord::new("announcement.expired").target("announcement", id),
        )
        .await
        .map_err(|e| NotifyError::Db(sqlx::Error::Protocol(e.to_string())))?;
    }
    Ok(announcement)
}

/// Whether `user_id` was sent `id` (so may read it without sending rights).
pub async fn was_sent_to(conn: &mut PgConnection, id: Uuid, user_id: Uuid) -> NotifyResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM notifications WHERE announcement_id = $1 AND user_id = $2)",
    )
    .bind(id)
    .bind(user_id)
    .fetch_one(conn)
    .await?)
}

/// A staff member reading an announcement sent to them marks its
/// notification read.
pub async fn mark_read_by(conn: &mut PgConnection, id: Uuid, user_id: Uuid) -> NotifyResult<()> {
    let marked = sqlx::query(
        "UPDATE notifications SET read_at = now() \
          WHERE announcement_id = $1 AND user_id = $2 AND read_at IS NULL",
    )
    .bind(id)
    .bind(user_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if marked > 0 {
        crate::signal(conn, user_id).await?;
    }
    Ok(())
}

/// An announcement as a portal account sees it.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PortalNotice {
    pub id: Uuid,
    pub title: String,
    /// Markdown.
    pub body: String,
    pub link: Option<String>,
    pub severity: Severity,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub read_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const PORTAL_SELECT: &str = "SELECT a.id, a.title, a.body, a.link, a.severity, a.expires_at, \
        p.read_at, a.created_at \
   FROM portal_announcements p JOIN announcements a ON a.id = p.announcement_id";

/// The account's announcements, newest first (up to `limit`).
pub async fn portal_list(
    conn: &mut PgConnection,
    account_id: Uuid,
    limit: u32,
) -> NotifyResult<Vec<PortalNotice>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{PORTAL_SELECT} WHERE p.account_id = $1 ORDER BY a.id DESC LIMIT $2"
    )))
    .bind(account_id)
    .bind(i64::from(limit))
    .fetch_all(conn)
    .await?)
}

/// How many of the account's announcements are unread.
pub async fn portal_unread(conn: &mut PgConnection, account_id: Uuid) -> NotifyResult<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM portal_announcements WHERE account_id = $1 AND read_at IS NULL",
    )
    .bind(account_id)
    .fetch_one(conn)
    .await?)
}

/// One of the account's announcements.
pub async fn portal_get(
    conn: &mut PgConnection,
    account_id: Uuid,
    id: Uuid,
) -> NotifyResult<PortalNotice> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{PORTAL_SELECT} WHERE p.account_id = $1 AND a.id = $2"
    )))
    .bind(account_id)
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(NotifyError::NotFound)
}

/// Marks one read (which also dismisses its banner), or all of them with
/// `id` `None`.
pub async fn portal_mark_read(
    conn: &mut PgConnection,
    account_id: Uuid,
    id: Option<Uuid>,
) -> NotifyResult<()> {
    let found = sqlx::query(
        "UPDATE portal_announcements SET read_at = coalesce(read_at, now()) \
          WHERE account_id = $1 AND ($2::uuid IS NULL OR announcement_id = $2)",
    )
    .bind(account_id)
    .bind(id)
    .execute(conn)
    .await?
    .rows_affected();
    if id.is_some() && found == 0 {
        return Err(NotifyError::NotFound);
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct QueuedPortalEmail {
    announcement_id: Uuid,
    account_id: Uuid,
    org_id: Uuid,
    recipient: String,
    name: String,
    title: String,
    body: String,
    severity: Severity,
    attempts: i32,
}

/// The portal's address for `org_id`'s contacts: its portal domain (set
/// there or above), else `fallback` (`http.portal_public_url`).
pub async fn portal_base(
    conn: &mut PgConnection,
    org_id: Uuid,
    fallback: Option<&str>,
) -> Option<String> {
    let domain = huxley_orgs::settings::value(conn, org_id, huxley_orgs::settings::PORTAL_DOMAIN)
        .await
        .ok()
        .flatten();
    match domain {
        Some(d) if d == "localhost" || d.starts_with("localhost:") => Some(format!("http://{d}")),
        Some(d) => Some(format!("https://{d}")),
        None => fallback.map(|u| u.trim_end_matches('/').to_owned()),
    }
}

/// A portal announcement email: linking to it in the portal at `base`, with
/// a manage link (`token`) and `List-Unsubscribe` header.
fn portal_message(
    q: &QueuedPortalEmail,
    base: &str,
    token: &str,
    public_url: Option<&str>,
) -> huxley_email::Email {
    let url = if base.is_empty() {
        String::new()
    } else {
        format!("{base}/notifications/{}", q.announcement_id)
    };
    let manage = (!base.is_empty()).then(|| format!("{base}/email-preferences/{token}"));
    let one_click = public_url.map(|p| huxley_email::ListUnsubscribe {
        url: format!(
            "{}/hooks/email/unsubscribe/{token}",
            p.trim_end_matches('/')
        ),
        one_click: true,
    });
    let unsubscribe = one_click.or_else(|| {
        manage.clone().map(|url| huxley_email::ListUnsubscribe {
            url,
            one_click: false,
        })
    });
    let email = huxley_email::action_email(
        &q.recipient,
        &q.title,
        &format!("Hi {},", q.name),
        if q.body.trim().is_empty() {
            &q.title
        } else {
            &q.body
        },
        "Open the Portal",
        &url,
        if q.severity == Severity::Critical {
            "You're getting this because your IT provider sent a critical announcement to \
             your company. Critical announcements are always emailed."
        } else {
            "You're getting this because your IT provider sent an announcement to your company."
        },
    );
    match &manage {
        Some(manage) => huxley_email::with_manage_link(
            email,
            "Unsubscribe from announcement emails",
            manage,
            unsubscribe,
        ),
        None => huxley_email::Email {
            sender: None,
            list_unsubscribe: unsubscribe,
            message_id: None,
            ..email
        },
    }
}

/// Sends one batch of queued portal announcement emails. Returns how many
/// were sent.
///
/// A contact who turned announcement emails off since it was queued isn't
/// emailed (unless it's critical). Each email links to a page in the portal
/// where its recipient can turn them off without signing in; its
/// `List-Unsubscribe` header is a one-click address on the API
/// (`public_url`, whose `/hooks/` paths reach the API directly) when that's
/// known, else the same page.
pub async fn send_portal_batch(
    db: &sqlx::PgPool,
    mailer: &huxley_email::Mailer,
    portal_url: Option<&str>,
    public_url: Option<&str>,
) -> NotifyResult<usize> {
    let mut tx = huxley_db::begin_scoped(db, &huxley_db::OrgScope::System)
        .await
        .map_err(|e| NotifyError::Db(sqlx::Error::Protocol(e.to_string())))?;
    let due: Vec<QueuedPortalEmail> = sqlx::query_as(
        "SELECT p.announcement_id, p.account_id, p.org_id, pa.email AS recipient, \
                coalesce(nullif(btrim(c.first_name), ''), pa.email) AS name, \
                a.title, a.body, a.severity, p.email_attempts AS attempts \
           FROM portal_announcements p \
           JOIN announcements a ON a.id = p.announcement_id \
           JOIN portal_accounts pa ON pa.id = p.account_id \
           JOIN crm_contacts c ON c.id = pa.contact_id \
          WHERE p.email_status = 'pending' AND p.email_next_at <= now() \
          ORDER BY p.email_next_at LIMIT 20 \
          FOR UPDATE OF p SKIP LOCKED",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut sent = 0;
    for q in due {
        if q.severity != Severity::Critical
            && !portal_email::wants(&mut tx, q.account_id, portal_email::ANNOUNCEMENTS).await?
        {
            sqlx::query(
                "UPDATE portal_announcements SET email_status = 'skipped', email_next_at = NULL \
                  WHERE announcement_id = $1 AND account_id = $2",
            )
            .bind(q.announcement_id)
            .bind(q.account_id)
            .execute(&mut *tx)
            .await?;
            continue;
        }
        let base = portal_base(&mut tx, q.org_id, portal_url)
            .await
            .unwrap_or_default();
        let token =
            portal_email::issue_link(&mut tx, q.account_id, portal_email::ANNOUNCEMENTS).await?;
        let result = mailer
            .send(portal_message(&q, &base, &token, public_url))
            .await;
        let attempts = q.attempts + 1;
        let (status, error, backoff) = match &result {
            Ok(()) => ("sent", None, None),
            Err(error) if attempts >= crate::MAX_EMAIL_ATTEMPTS => {
                ("failed", Some(error.to_string()), None)
            }
            // 1, 2, 4, 8 minutes between tries.
            Err(error) => (
                "pending",
                Some(error.to_string()),
                Some(time::Duration::minutes(1_i64 << (attempts - 1).clamp(0, 4))),
            ),
        };
        sqlx::query(
            "UPDATE portal_announcements SET email_status = $3::notification_email_status, \
                    email_attempts = $4, email_error = $5, \
                    email_next_at = CASE WHEN $6::interval IS NULL THEN NULL ELSE now() + $6 END \
              WHERE announcement_id = $1 AND account_id = $2",
        )
        .bind(q.announcement_id)
        .bind(q.account_id)
        .bind(status)
        .bind(attempts)
        .bind(error)
        .bind(backoff)
        .execute(&mut *tx)
        .await?;
        if result.is_ok() {
            sent += 1;
        } else {
            tracing::warn!(status, attempts, "portal announcement email failed");
        }
    }
    tx.commit().await?;
    Ok(sent)
}

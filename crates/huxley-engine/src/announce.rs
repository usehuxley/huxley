//! The `core.announce` step (ADR-135): an announcement to client contacts in
//! the portal and, from the top organization, to staff. Sent in the
//! transaction that records the step's result, so it goes out exactly once.
//!
//! Scope: clients come from the run's organization and those below it where
//! the portal is on, as other steps reach only the run's subtree; a chosen
//! organization outside it fails the step. Staff belong to the instance, so
//! only a workflow at the top organization may announce to them (as
//! `notification:send` must be held at the top to send to staff by hand).
//! The step needs no permission of its own: like every other step it acts
//! for the workflow's organization, and whoever may publish a workflow
//! there may already message its clients (`core.email`, ticket replies).

use huxley_core::{RequestContext, Via};
use huxley_hwf::duration;
use huxley_notify::NotifyError;
use huxley_notify::announcements::{
    self, Audience, ClientAudience, NewAnnouncement, SentByRun, Severity, StaffAudience,
};
use serde_json::{Value as Json, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::notify::{Target, targets};
use crate::walk::error;
use crate::{EngineError, EngineResult};

/// The portal module (`huxley_portal::MODULE`): clients are reached where
/// it's on.
const PORTAL: &str = "portal";

/// A string field, empty when missing.
fn text<'a>(input: &'a Json, field: &str) -> &'a str {
    input[field].as_str().map_or("", str::trim)
}

fn flag(input: &Json, field: &str) -> bool {
    match &input[field] {
        Json::Bool(b) => *b,
        Json::String(s) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn severity(input: &Json) -> Result<Severity, Json> {
    match text(input, "severity") {
        "" | "info" => Ok(Severity::Info),
        "warning" => Ok(Severity::Warning),
        "critical" => Ok(Severity::Critical),
        other => Err(error(
            "input",
            format!("severity {other:?}: use info, warning or critical"),
        )),
    }
}

fn expiry(input: &Json) -> Result<Option<OffsetDateTime>, Json> {
    let (at, within) = (text(input, "expires_at"), text(input, "expires_in"));
    match (at, within) {
        ("", "") => Ok(None),
        (at, "") => OffsetDateTime::parse(at, &Rfc3339)
            .map(Some)
            .map_err(|_| error("input", format!("expires_at {at:?} isn't a timestamp"))),
        ("", within) => duration::parse(within)
            .and_then(|d| time::Duration::try_from(d).ok())
            .map(|d| Some(OffsetDateTime::now_utc() + d))
            .ok_or_else(|| error("input", format!("expires_in {within:?} isn't a duration"))),
        _ => Err(error("input", "use expires_at or expires_in, not both")),
    }
}

/// `clients`: `all`, an organization id, or a list of them.
fn client_audience(input: &Json) -> Result<Option<ClientAudience>, Json> {
    let entries: Vec<&str> = match &input["clients"] {
        Json::Null => return Ok(None),
        Json::String(s) => vec![s.as_str()],
        Json::Array(items) => items
            .iter()
            .filter(|i| !i.is_null())
            .map(|i| {
                i.as_str()
                    .ok_or_else(|| error("input", "clients are organization ids"))
            })
            .collect::<Result<_, _>>()?,
        _ => return Err(error("input", "clients is `all` or organization ids")),
    };
    let entries: Vec<&str> = entries
        .into_iter()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect();
    if entries.is_empty() {
        return Ok(None);
    }
    let mut audience = ClientAudience {
        admins_only: flag(input, "admins_only"),
        ..ClientAudience::default()
    };
    for entry in entries {
        if entry == "all" {
            audience.all = true;
        } else {
            let org = entry
                .trim_start_matches("org:")
                .parse::<Uuid>()
                .map_err(|_| {
                    error(
                        "input",
                        format!("clients: {entry:?} isn't an organization id"),
                    )
                })?;
            audience.orgs.push(org);
        }
    }
    Ok(Some(audience))
}

/// `staff`: `everyone`, or `user:<id>`, `team:<id>`, `role:<key>` (one or a
/// list). Role keys become the roles with that key.
async fn staff_audience(
    conn: &mut PgConnection,
    input: &Json,
) -> EngineResult<Result<Option<StaffAudience>, Json>> {
    let staff = &input["staff"];
    if staff.is_null() || staff.as_str().is_some_and(|s| s.trim().is_empty()) {
        return Ok(Ok(None));
    }
    let mut audience = StaffAudience::default();
    let listed: Vec<Json> = match staff {
        Json::Array(items) => items.clone(),
        one => vec![one.clone()],
    };
    let mut rest = Vec::new();
    for item in listed {
        if item.as_str().map(str::trim) == Some("everyone") {
            audience.everyone = true;
        } else {
            rest.push(item);
        }
    }
    if !rest.is_empty() {
        let parsed = match targets(&Json::Array(rest)) {
            Ok(parsed) => parsed,
            Err(e) => return Ok(Err(e)),
        };
        for target in parsed {
            match target {
                Target::User(id) => audience.users.push(id),
                Target::Team(id) => audience.teams.push(id),
                Target::Role(key) => {
                    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM roles WHERE key = $1")
                        .bind(&key)
                        .fetch_all(&mut *conn)
                        .await?;
                    if ids.is_empty() {
                        return Ok(Err(error("input", format!("there's no role {key:?}"))));
                    }
                    audience.roles.extend(ids);
                }
                Target::AccountTeam(_) | Target::Permission(_) => {
                    return Ok(Err(error(
                        "definition",
                        "staff: account_team and permission aren't supported here; use user:, team: or role:",
                    )));
                }
            }
        }
    }
    Ok(Ok(Some(audience)))
}

/// The organizations at and below `org_id` where the portal is on.
async fn client_orgs(conn: &mut PgConnection, org_id: Uuid) -> EngineResult<Vec<Uuid>> {
    if !huxley_modules::is_active(&mut *conn, PORTAL)
        .await
        .map_err(|e| EngineError::Document(e.to_string()))?
    {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(
        "SELECT o.id FROM organizations o \
           JOIN organizations here ON here.id = $1 AND o.path <@ here.path \
          WHERE NOT EXISTS (SELECT 1 FROM module_settings s \
                              JOIN organizations d ON d.id = s.org_id AND d.parent_id IS NOT NULL \
                             WHERE s.module_key = $2 AND NOT s.enabled AND o.path <@ d.path)",
    )
    .bind(org_id)
    .bind(PORTAL)
    .fetch_all(conn)
    .await?)
}

/// Sends the announcement. The outer result is infrastructure; the inner
/// one is the step's outcome.
pub(crate) async fn send(
    conn: &mut PgConnection,
    org_id: Uuid,
    run_id: Uuid,
    input: &Json,
) -> EngineResult<Result<Json, Json>> {
    let clients = match client_audience(input) {
        Ok(clients) => clients,
        Err(e) => return Ok(Err(e)),
    };
    let staff = match staff_audience(&mut *conn, input).await? {
        Ok(staff) => staff,
        Err(e) => return Ok(Err(e)),
    };
    if staff.is_some() {
        let top: bool =
            sqlx::query_scalar("SELECT parent_id IS NULL FROM organizations WHERE id = $1")
                .bind(org_id)
                .fetch_one(&mut *conn)
                .await?;
        if !top {
            return Ok(Err(error(
                "scope",
                "only workflows at the top organization can announce to staff",
            )));
        }
    }
    let (severity, expires_at) = match (severity(input), expiry(input)) {
        (Ok(s), Ok(e)) => (s, e),
        (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
    };
    let new = NewAnnouncement {
        title: text(input, "title").to_owned(),
        body: input["body"].as_str().unwrap_or_default().to_owned(),
        link: Some(text(input, "link").to_owned()).filter(|l| !l.is_empty()),
        severity,
        email: flag(input, "email"),
        expires_at,
        audience: Audience { staff, clients },
    };
    let allowed = if new.audience.clients().is_some() {
        client_orgs(&mut *conn, org_id).await?
    } else {
        Vec::new()
    };
    let workflow_id: Option<Uuid> =
        sqlx::query_scalar("SELECT workflow_id FROM runs WHERE id = $1")
            .bind(run_id)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
    let ctx = RequestContext::system(Via::Workflow);
    let run = SentByRun {
        workflow_id,
        run_id,
    };
    match announcements::send_from_run(conn, &ctx, &new, &allowed, run).await {
        Ok(sent) => Ok(Ok(json!({
            "announcement_id": sent.id,
            "staff_recipients": sent.staff_recipients,
            "client_recipients": sent.client_recipients,
        }))),
        Err(NotifyError::Invalid { field, message }) => {
            Ok(Err(error("input", format!("{field}: {message}"))))
        }
        Err(NotifyError::OrgNotAllowed(org)) => Ok(Err(error(
            "scope",
            format!(
                "organization {org} isn't the run's organization or below it, or the portal is off there"
            ),
        ))),
        Err(e) => Err(EngineError::Document(e.to_string())),
    }
}

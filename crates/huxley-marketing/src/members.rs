//! Campaign members: contacts in a campaign, and how they responded.
//!
//! - Added one at a time, in bulk, or from a list (a snapshot of who's on
//!   it then); only contacts of the campaign's organization or below.
//! - Statuses are set by hand (one or many at once); campaign email sets
//!   `sent`, `unsubscribed` and `bounced` itself.
//! - Raises `marketing.member.added` and `marketing.member.status_changed`
//!   (each with the campaign and contact), for workflows.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::campaigns::{self, Campaign, Status as CampaignStatus};
use crate::consent::ConsentStatus;
use crate::lists::{self, CONTACT_COLUMNS, CONTACT_JOINS, dedup};
use crate::{MarketingResult, invalid, text};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum MemberStatus {
    #[default]
    Targeted,
    Sent,
    Responded,
    Registered,
    Attended,
    NoShow,
    Converted,
    Unsubscribed,
    Bounced,
}

impl MemberStatus {
    /// Statuses that count as a response.
    pub fn is_response(self) -> bool {
        matches!(
            self,
            Self::Responded | Self::Registered | Self::Attended | Self::Converted
        )
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = CampaignMember)]
pub struct Member {
    pub contact_id: Uuid,
    pub name: String,
    pub email: Option<String>,
    pub job_title: Option<String>,
    pub org_id: Uuid,
    pub org_name: String,
    pub consent: Option<ConsentStatus>,
    pub status: MemberStatus,
    pub list_id: Option<Uuid>,
    pub list_name: Option<String>,
    pub note: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub responded_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub added_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct MemberFilter {
    pub status: Option<MemberStatus>,
    /// In the name, the email or the company.
    pub q: Option<String>,
    /// At most this many (default 500, at most 50000).
    pub limit: Option<i64>,
}

/// Contacts to add: by id, or everyone on a list.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = AddCampaignMembers)]
pub struct AddMembers {
    #[serde(default)]
    pub contact_ids: Vec<Uuid>,
    /// Everyone on this list now.
    #[serde(default)]
    pub list_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = AddedCampaignMembers)]
pub struct Added {
    /// New members.
    pub added: u64,
    /// Already in the campaign.
    pub already: u64,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = SetCampaignMemberStatus)]
pub struct SetStatus {
    pub contact_ids: Vec<Uuid>,
    pub status: MemberStatus,
    /// Replaces the members' note when given.
    #[serde(default)]
    pub note: Option<String>,
}

/// A campaign a contact is in.
#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = ContactCampaign)]
pub struct ContactCampaign {
    pub campaign_id: Uuid,
    pub number: i64,
    pub name: String,
    pub campaign_status: CampaignStatus,
    pub status: MemberStatus,
    #[serde(with = "time::serde::rfc3339")]
    pub added_at: OffsetDateTime,
}

const SELECT: &str = "m.status, m.list_id, ml.name AS list_name, m.note, m.responded_at, \
    m.added_at, m.updated_at \
    FROM marketing_campaign_members m \
    JOIN crm_contacts c ON c.id = m.contact_id";

/// A campaign's members you can see, by name.
pub async fn list(
    conn: &mut PgConnection,
    campaign_id: Uuid,
    filter: &MemberFilter,
) -> MarketingResult<Vec<Member>> {
    campaigns::get(&mut *conn, campaign_id).await?;
    let q = filter.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {CONTACT_COLUMNS}, {SELECT} {CONTACT_JOINS} \
           LEFT JOIN marketing_lists ml ON ml.id = m.list_id \
          WHERE m.campaign_id = $1 AND ($2::text IS NULL OR m.status = $2) \
            AND ($3::text IS NULL OR (c.first_name || ' ' || c.last_name) ILIKE '%' || $3 || '%' \
                 OR c.email ILIKE '%' || $3 || '%' OR g.name ILIKE '%' || $3 || '%') \
          ORDER BY lower(c.last_name), lower(c.first_name), c.id LIMIT $4"
    )))
    .bind(campaign_id)
    .bind(filter.status)
    .bind(q)
    .bind(filter.limit.unwrap_or(500).clamp(1, 50_000))
    .fetch_all(conn)
    .await?)
}

async fn member_event(
    conn: &mut PgConnection,
    event: &'static str,
    campaign: &Campaign,
    contact_id: Uuid,
    status: MemberStatus,
    previous: Option<MemberStatus>,
) -> MarketingResult<()> {
    outbox::emit(
        conn,
        DomainEvent {
            event_type: event,
            org_id: Some(campaign.org_id),
            subject_type: "campaign",
            subject_id: campaign.id,
            payload: json!({
                "campaignId": campaign.id,
                "campaignNumber": campaign.number,
                "campaignName": campaign.name,
                "contactId": contact_id,
                "status": status,
                "previousStatus": previous,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Adds contacts (or a list's) to a campaign. Contacts outside its
/// organizations are refused; ones already in it are left as they are.
pub async fn add(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    campaign_id: Uuid,
    input: &AddMembers,
) -> MarketingResult<Added> {
    let campaign = campaigns::get(&mut *conn, campaign_id).await?;
    let mut ids = input.contact_ids.clone();
    if let Some(list_id) = input.list_id {
        let list = lists::get(&mut *conn, list_id).await?;
        if list.org_id != campaign.org_id {
            let inside: bool = sqlx::query_scalar(
                "SELECT (SELECT path FROM organizations WHERE id = $1) \
                     <@ (SELECT path FROM organizations WHERE id = $2)",
            )
            .bind(list.org_id)
            .bind(campaign.org_id)
            .fetch_one(&mut *conn)
            .await?;
            if !inside {
                return invalid("listId", "the list isn't in this campaign's organizations");
            }
        }
        ids.extend(lists::all_ids(&mut *conn, list_id).await?);
    }
    let ids = dedup(&ids);
    if ids.is_empty() {
        return invalid("contactIds", "choose contacts or a list");
    }
    if ids.len() > 50_000 {
        return invalid("contactIds", "at most 50000 at a time");
    }
    let ok = lists::reachable(&mut *conn, campaign.org_id, &ids).await?;
    if ok.len() < ids.len() {
        return invalid(
            "contactIds",
            "some contacts aren't in this campaign's organizations",
        );
    }
    let added: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO marketing_campaign_members (campaign_id, contact_id, org_id, list_id, added_by) \
         SELECT $1, unnest($2::uuid[]), $3, $4, $5 ON CONFLICT DO NOTHING RETURNING contact_id",
    )
    .bind(campaign_id)
    .bind(&ok)
    .bind(campaign.org_id)
    .bind(input.list_id)
    .bind(ctx.actor.id())
    .fetch_all(&mut *conn)
    .await?;
    for contact_id in &added {
        member_event(
            &mut *conn,
            "marketing.member.added",
            &campaign,
            *contact_id,
            MemberStatus::Targeted,
            None,
        )
        .await?;
    }
    if !added.is_empty() {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("marketing.members_added")
                .org(campaign.org_id)
                .target("campaign", campaign_id)
                .details(json!({ "added": added.len(), "listId": input.list_id })),
        )
        .await?;
    }
    let added_count = added.len() as u64;
    Ok(Added {
        added: added_count,
        already: ok.len() as u64 - added_count,
    })
}

/// Sets members' status (and note). Returns how many changed.
pub async fn set_status(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    campaign_id: Uuid,
    input: &SetStatus,
) -> MarketingResult<u64> {
    let note = text("note", input.note.as_deref(), 2000)?;
    if input.contact_ids.len() > 50_000 {
        return invalid("contactIds", "at most 50000 at a time");
    }
    let changed = apply_status(
        &mut *conn,
        campaign_id,
        &input.contact_ids,
        input.status,
        input.note.is_some().then_some(note.as_deref()),
    )
    .await?;
    if changed > 0 {
        let campaign = campaigns::get(&mut *conn, campaign_id).await?;
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("marketing.member_status_set")
                .org(campaign.org_id)
                .target("campaign", campaign_id)
                .details(json!({ "status": input.status, "changed": changed })),
        )
        .await?;
    }
    Ok(changed)
}

/// Sets members' status, raising `marketing.member.status_changed` for
/// each that changed. `note`: `Some` replaces the note (`Some(None)`
/// clears it). For campaign email too.
pub async fn apply_status(
    conn: &mut PgConnection,
    campaign_id: Uuid,
    contact_ids: &[Uuid],
    status: MemberStatus,
    note: Option<Option<&str>>,
) -> MarketingResult<u64> {
    let campaign = campaigns::get(&mut *conn, campaign_id).await?;
    let changed: Vec<(Uuid, MemberStatus)> = sqlx::query_as(
        "WITH old AS (SELECT contact_id, status FROM marketing_campaign_members \
                       WHERE campaign_id = $1 AND contact_id = ANY($2) FOR UPDATE) \
         UPDATE marketing_campaign_members m SET status = $3, \
                note = CASE WHEN $4 THEN $5 ELSE m.note END, \
                responded_at = CASE WHEN $6 THEN coalesce(m.responded_at, now()) ELSE m.responded_at END, \
                updated_at = now() \
           FROM old WHERE m.campaign_id = $1 AND m.contact_id = old.contact_id \
            AND (old.status <> $3 OR ($4 AND m.note IS DISTINCT FROM $5)) \
         RETURNING m.contact_id, old.status",
    )
    .bind(campaign_id)
    .bind(contact_ids)
    .bind(status)
    .bind(note.is_some())
    .bind(note.flatten())
    .bind(status.is_response())
    .fetch_all(&mut *conn)
    .await?;
    for (contact_id, previous) in &changed {
        if *previous != status {
            member_event(
                &mut *conn,
                "marketing.member.status_changed",
                &campaign,
                *contact_id,
                status,
                Some(*previous),
            )
            .await?;
        }
    }
    Ok(changed.len() as u64)
}

/// Takes contacts out of a campaign. Returns how many were in it.
pub async fn remove(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    campaign_id: Uuid,
    contact_ids: &[Uuid],
) -> MarketingResult<u64> {
    let campaign = campaigns::get(&mut *conn, campaign_id).await?;
    let removed = sqlx::query(
        "DELETE FROM marketing_campaign_members WHERE campaign_id = $1 AND contact_id = ANY($2)",
    )
    .bind(campaign_id)
    .bind(contact_ids)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if removed > 0 {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("marketing.members_removed")
                .org(campaign.org_id)
                .target("campaign", campaign_id)
                .details(json!({ "removed": removed })),
        )
        .await?;
    }
    Ok(removed)
}

/// The campaigns a contact is in that you can see, newest first.
pub async fn for_contact(
    conn: &mut PgConnection,
    contact_id: Uuid,
) -> MarketingResult<Vec<ContactCampaign>> {
    Ok(sqlx::query_as(
        "SELECT c.id AS campaign_id, c.number, c.name, c.status AS campaign_status, m.status, m.added_at \
           FROM marketing_campaign_members m JOIN marketing_campaigns c ON c.id = m.campaign_id \
          WHERE m.contact_id = $1 ORDER BY m.added_at DESC LIMIT 200",
    )
    .bind(contact_id)
    .fetch_all(conn)
    .await?)
}

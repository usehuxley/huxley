//! Vendor risk (ADR-106, ADR-132): an organization's assessments of the
//! directory vendors it depends on, their documents with expiry, and the
//! risks about them. The vendor itself (name, website, contact details) is
//! in the vendors directory (`vendors`); a vendor here is one
//! organization's assessment of it.

use bytes::Bytes;
use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use huxley_db::outbox::{self, DomainEvent};
use huxley_storage::Storage;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::programs::date;
use crate::{GrcError, GrcResult, required, text};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = GrcVendorCriticality)]
pub enum Criticality {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = GrcVendorStatus)]
pub enum Status {
    Active,
    Offboarded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = GrcVendorDocumentKind)]
pub enum DocumentKind {
    Soc2Report,
    IsoCertificate,
    InsuranceCertificate,
    Dpa,
    PenTest,
    /// A security questionnaire the vendor completed.
    Questionnaire,
    Other,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = GrcVendor)]
pub struct Vendor {
    /// The assessment.
    pub id: Uuid,
    /// The directory vendor assessed.
    pub vendor_id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    /// The directory vendor's name and website.
    pub name: String,
    pub website: Option<String>,
    pub service: Option<String>,
    pub criticality: Criticality,
    pub data_handled: Option<String>,
    pub owner_id: Option<Uuid>,
    pub owner_name: Option<String>,
    pub status: Status,
    pub review_interval_days: i32,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub next_review_on: Date,
    pub review_due: bool,
    pub notes: Option<String>,
    pub documents: i64,
    /// Documents past their date.
    pub expired_documents: i64,
    /// Open risks about the vendor.
    pub open_risks: i64,
    pub version_marker: OffsetDateTime,
}

const SELECT: &str = "SELECT v.id, v.vendor_id, v.org_id, o.name AS org_name, dv.name, dv.website, v.service, v.criticality, \
        v.data_handled, v.owner_id, u.display_name AS owner_name, v.status, v.review_interval_days, v.next_review_on, \
        (v.status = 'active' AND v.next_review_on <= current_date) AS review_due, v.notes, \
        (SELECT count(*) FROM grc_vendor_documents d WHERE d.vendor_id = v.id) AS documents, \
        (SELECT count(*) FROM grc_vendor_documents d WHERE d.vendor_id = v.id AND d.valid_until < current_date) AS expired_documents, \
        (SELECT count(*) FROM grc_risks r WHERE r.vendor_id = v.id AND r.status <> 'closed') AS open_risks, \
        v.updated_at AS version_marker \
     FROM grc_vendors v JOIN vendors dv ON dv.id = v.vendor_id JOIN organizations o ON o.id = v.org_id \
     LEFT JOIN users u ON u.id = v.owner_id";

#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct VendorFilter {
    pub org_id: Option<Uuid>,
    /// Assessments of this directory vendor.
    pub vendor_id: Option<Uuid>,
    /// Offboarded vendors are left out unless asked for.
    #[serde(default)]
    pub offboarded: bool,
    /// Searches the vendor's name, what they provide and the organization's name.
    pub q: Option<String>,
}

pub async fn list(conn: &mut PgConnection, f: &VendorFilter) -> GrcResult<Vec<Vendor>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE ($1::uuid IS NULL OR v.org_id = $1) AND ($2 OR v.status = 'active') \
           AND ($3::uuid IS NULL OR v.vendor_id = $3) \
           AND ($4::text IS NULL OR dv.name ILIKE $4 OR v.service ILIKE $4 OR o.name ILIKE $4) \
         ORDER BY CASE v.criticality WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, \
           lower(dv.name), lower(o.name) \
         LIMIT 1000"
    )))
    .bind(f.org_id)
    .bind(f.offboarded)
    .bind(f.vendor_id)
    .bind(crate::search_pattern(f.q.as_deref()))
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> GrcResult<Vendor> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE v.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(GrcError::NotFound)
}

pub async fn org_of(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT org_id FROM grc_vendors WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = GrcVendorInput)]
pub struct VendorInput {
    pub org_id: Uuid,
    /// The directory vendor to assess (when adding one).
    #[serde(default)]
    pub vendor_id: Option<Uuid>,
    /// Or, when adding one, the vendor's name: the provider's directory
    /// vendor by that name, added to the directory (with `website`) if
    /// there's none. Change the name and website in the directory.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    /// What they provide to this organization.
    #[serde(default)]
    pub service: Option<String>,
    pub criticality: Criticality,
    #[serde(default)]
    pub data_handled: Option<String>,
    #[serde(default)]
    pub owner_id: Option<Uuid>,
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    pub review_interval_days: Option<i32>,
    #[serde(default)]
    pub notes: Option<String>,
}

struct Clean {
    service: Option<String>,
    data: Option<String>,
    notes: Option<String>,
    interval: i32,
}

/// The name and website given to add a vendor by name: checked, before
/// the directory is searched or added to.
pub fn named(input: &VendorInput) -> GrcResult<(String, Option<String>)> {
    let website = text("website", input.website.as_deref(), 500)?;
    if website
        .as_deref()
        .is_some_and(|w| !(w.starts_with("https://") || w.starts_with("http://")))
    {
        return Err(GrcError::invalid("website", "an http(s) address"));
    }
    let name = required("name", input.name.as_deref().unwrap_or_default(), 200)?;
    Ok((name, website))
}

fn clean(input: &VendorInput) -> GrcResult<Clean> {
    let interval = input.review_interval_days.unwrap_or(365);
    if !(30..=1095).contains(&interval) {
        return Err(GrcError::invalid("reviewIntervalDays", "30 to 1,095 days"));
    }
    Ok(Clean {
        service: text("service", input.service.as_deref(), 500)?,
        data: text("dataHandled", input.data_handled.as_deref(), 2_000)?,
        notes: text("notes", input.notes.as_deref(), 10_000)?,
        interval,
    })
}

/// Adds the organization's assessment of directory vendor `vendor` (of
/// the organization's provider), marking the vendor as used by it when it's
/// a client. Run in system scope.
pub async fn create(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    vendor: Uuid,
    input: &VendorInput,
) -> GrcResult<Vendor> {
    let c = clean(input)?;
    let found: Option<(String, bool)> = sqlx::query_as(
        "SELECT name, EXISTS (SELECT 1 FROM grc_vendors g WHERE g.vendor_id = v.id AND g.org_id = $2) \
           FROM vendors v WHERE v.id = $1 AND v.org_id = huxley_provider_of($2)",
    )
    .bind(vendor)
    .bind(input.org_id)
    .fetch_optional(&mut *conn)
    .await?;
    let name = match found {
        None => {
            return Err(GrcError::invalid(
                "vendorId",
                "a vendor in the organization's provider's directory",
            ));
        }
        Some((_, true)) => {
            return Err(GrcError::invalid(
                "vendorId",
                "the organization already has this vendor in its register",
            ));
        }
        Some((name, false)) => name,
    };
    // The client now uses the vendor (audited like marking it by hand).
    let provider: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO vendor_clients (vendor_id, org_id, created_by) \
         SELECT v.id, $2, $3 FROM vendors v WHERE v.id = $1 AND v.org_id <> $2 ON CONFLICT DO NOTHING \
         RETURNING (SELECT v.org_id FROM vendors v WHERE v.id = $1)",
    )
    .bind(vendor)
    .bind(input.org_id)
    .bind(ctx.actor.id())
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(provider) = provider {
        audit::record(
            &mut *conn,
            ctx,
            AuditRecord::new("vendor.client_added")
                .org(provider)
                .target("vendor", vendor)
                .details(json!({ "name": name, "clientId": input.org_id, "automatic": true })),
        )
        .await?;
    }
    let id = huxley_core::new_id();
    sqlx::query(
        "INSERT INTO grc_vendors (id, org_id, vendor_id, service, criticality, data_handled, owner_id, \
            review_interval_days, next_review_on, notes, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, current_date + $8, $9, $10)",
    )
    .bind(id)
    .bind(input.org_id)
    .bind(vendor)
    .bind(&c.service)
    .bind(input.criticality)
    .bind(&c.data)
    .bind(input.owner_id)
    .bind(c.interval)
    .bind(&c.notes)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_vendor.created")
            .org(input.org_id)
            .target("grc_vendor", id)
            .details(json!({ "name": name, "vendorId": vendor, "criticality": input.criticality })),
    )
    .await?;
    get(conn, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    input: &VendorInput,
) -> GrcResult<Vendor> {
    let current = get(&mut *conn, id).await?;
    if current.org_id != input.org_id {
        return Err(GrcError::invalid(
            "orgId",
            "a vendor stays with its organization",
        ));
    }
    if input.vendor_id.is_some_and(|v| v != current.vendor_id) {
        return Err(GrcError::invalid(
            "vendorId",
            "an assessment stays with its vendor",
        ));
    }
    if input.name.is_some() || input.website.is_some() {
        return Err(GrcError::invalid(
            "name",
            "change the name and website in the vendors directory",
        ));
    }
    let org = current.org_id;
    let c = clean(input)?;
    sqlx::query(
        "UPDATE grc_vendors SET service = $2, criticality = $3, data_handled = $4, \
            owner_id = $5, status = coalesce($6, status), review_interval_days = $7, notes = $8, updated_at = now() \
         WHERE id = $1",
    )
    .bind(id)
    .bind(&c.service)
    .bind(input.criticality)
    .bind(&c.data)
    .bind(input.owner_id)
    .bind(input.status)
    .bind(c.interval)
    .bind(&c.notes)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_vendor.updated")
            .org(org)
            .target("grc_vendor", id)
            .details(
                json!({ "name": current.name, "criticality": input.criticality, "status": input.status }),
            ),
    )
    .await?;
    get(conn, id).await
}

/// Records a review: the next is due a review interval from today.
pub async fn reviewed(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<Vendor> {
    let org = org_of(&mut *conn, id).await?.ok_or(GrcError::NotFound)?;
    sqlx::query(
        "UPDATE grc_vendors SET next_review_on = current_date + review_interval_days, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_vendor.reviewed")
            .org(org)
            .target("grc_vendor", id),
    )
    .await?;
    get(conn, id).await
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = GrcVendorDocument)]
pub struct VendorDocument {
    pub id: Uuid,
    pub vendor_id: Uuid,
    pub kind: DocumentKind,
    pub title: String,
    pub file_name: Option<String>,
    pub size_bytes: Option<i64>,
    #[serde(with = "date::option")]
    #[schema(value_type = Option<String>, format = Date)]
    pub valid_until: Option<Date>,
    pub expired: bool,
    pub uploaded_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub async fn documents(conn: &mut PgConnection, vendor: Uuid) -> GrcResult<Vec<VendorDocument>> {
    Ok(sqlx::query_as(
        "SELECT d.id, d.vendor_id, d.kind, d.title, d.file_name, d.size_bytes, d.valid_until, \
            coalesce(d.valid_until < current_date, false) AS expired, u.display_name AS uploaded_by_name, d.created_at \
         FROM grc_vendor_documents d LEFT JOIN users u ON u.id = d.uploaded_by \
         WHERE d.vendor_id = $1 ORDER BY d.created_at DESC",
    )
    .bind(vendor)
    .fetch_all(conn)
    .await?)
}

/// A document to keep about a vendor.
#[derive(Debug)]
pub struct DocumentUpload<'a> {
    pub kind: DocumentKind,
    pub title: &'a str,
    pub valid_until: Option<Date>,
    pub file_name: &'a str,
    pub content_type: &'a str,
    pub data: Bytes,
}

pub async fn add_document(
    conn: &mut PgConnection,
    storage: &Storage,
    ctx: &RequestContext,
    vendor: Uuid,
    upload: DocumentUpload<'_>,
) -> GrcResult<VendorDocument> {
    let org = org_of(&mut *conn, vendor)
        .await?
        .ok_or(GrcError::NotFound)?;
    let title = required("title", upload.title, 300)?;
    let max = storage.max_upload_bytes();
    if upload.data.len() as u64 > max {
        return Err(GrcError::TooLarge(max / (1024 * 1024)));
    }
    if upload.data.is_empty() {
        return Err(GrcError::invalid("file", "the file is empty"));
    }
    let name = crate::evidence::safe_name(upload.file_name);
    let id = huxley_core::new_id();
    let key = format!("grc/vendors/{vendor}/{id}");
    let size = i64::try_from(upload.data.len()).unwrap_or(i64::MAX);
    storage.put(&key, upload.data).await?;
    sqlx::query(
        "INSERT INTO grc_vendor_documents (id, vendor_id, org_id, kind, title, storage_key, file_name, content_type, \
            size_bytes, valid_until, uploaded_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(id)
    .bind(vendor)
    .bind(org)
    .bind(upload.kind)
    .bind(&title)
    .bind(&key)
    .bind(&name)
    .bind(upload.content_type.chars().take(100).collect::<String>())
    .bind(size)
    .bind(upload.valid_until)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    if storage.scans_uploads() {
        huxley_db::scans::queue(
            &mut *conn,
            huxley_db::scans::NewScan {
                storage_key: &key,
                org_id: org,
                source: huxley_db::scans::Source::VendorDocument,
                record_id: id,
                filename: &name,
                size_bytes: size,
            },
        )
        .await?;
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_vendor.document_added")
            .org(org)
            .target("grc_vendor", vendor)
            .details(json!({ "documentId": id, "title": title, "kind": upload.kind })),
    )
    .await?;
    documents(conn, vendor)
        .await?
        .into_iter()
        .find(|d| d.id == id)
        .ok_or(GrcError::NotFound)
}

pub async fn document_vendor(conn: &mut PgConnection, id: Uuid) -> GrcResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("SELECT vendor_id FROM grc_vendor_documents WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn document_file(
    conn: &mut PgConnection,
    storage: &Storage,
    id: Uuid,
) -> GrcResult<(String, Bytes)> {
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT storage_key, file_name FROM grc_vendor_documents WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let (key, name) = row.ok_or(GrcError::NotFound)?;
    let scan = huxley_db::scans::status(&mut *conn, &key).await?;
    if !scan.servable(storage.holds_unscanned()) {
        return Err(GrcError::Withheld(scan));
    }
    Ok((
        name.unwrap_or_else(|| "document".into()),
        storage.get(&key).await?,
    ))
}

pub async fn delete_document(
    conn: &mut PgConnection,
    storage: &Storage,
    ctx: &RequestContext,
    id: Uuid,
) -> GrcResult<()> {
    let row: Option<(Uuid, Uuid, String, String)> = sqlx::query_as(
        "DELETE FROM grc_vendor_documents WHERE id = $1 RETURNING vendor_id, org_id, storage_key, title",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let (vendor, org, key, title) = row.ok_or(GrcError::NotFound)?;
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("grc_vendor.document_removed")
            .org(org)
            .target("grc_vendor", vendor)
            .details(json!({ "documentId": id, "title": title })),
    )
    .await?;
    let _ = storage.delete(&key).await;
    Ok(())
}

/// Something about a vendor to tell its owner.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = GrcVendorReminder)]
pub struct VendorReminder {
    /// The assessment.
    pub vendor_id: Uuid,
    /// Where to look: the vendor's Risk tab, at this organization.
    pub link: String,
    pub vendor: String,
    pub org_name: String,
    /// `review_due` or `document_expiring`.
    pub kind: String,
    /// The document, for `document_expiring`.
    pub document: Option<String>,
    #[serde(with = "date::required")]
    #[schema(value_type = String, format = Date)]
    pub on: Date,
    pub recipient: Option<String>,
}

/// Vendor reviews due within `days` and documents expiring within `days`,
/// each announced once (`vendor.review_due`, `vendor_document.expiring`).
pub async fn reminders(conn: &mut PgConnection, days: i32) -> GrcResult<Vec<VendorReminder>> {
    let mut out = Vec::new();
    let due: Vec<(Uuid, Date)> = sqlx::query_as(
        "UPDATE grc_vendors SET review_notified_for = next_review_on \
         WHERE status = 'active' AND next_review_on <= current_date + $1 \
           AND review_notified_for IS DISTINCT FROM next_review_on RETURNING id, next_review_on",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    for (id, on) in due {
        let v = get(&mut *conn, id).await?;
        emit(
            &mut *conn,
            "vendor.review_due",
            &v,
            json!({ "dueOn": on.to_string() }),
        )
        .await?;
        out.push(VendorReminder {
            vendor_id: id,
            link: link(&v),
            vendor: v.name.clone(),
            org_name: v.org_name.clone(),
            kind: "review_due".into(),
            document: None,
            on,
            recipient: v.owner_id.map(|o| format!("user:{o}")),
        });
    }
    let docs: Vec<(Uuid, Uuid, String, Date)> = sqlx::query_as(
        "UPDATE grc_vendor_documents d SET expiry_notified_at = now() FROM grc_vendors v \
         WHERE v.id = d.vendor_id AND v.status = 'active' AND d.expiry_notified_at IS NULL \
           AND d.valid_until IS NOT NULL AND d.valid_until <= current_date + $1 \
         RETURNING d.id, d.vendor_id, d.title, d.valid_until",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    for (doc, vendor, title, on) in docs {
        let v = get(&mut *conn, vendor).await?;
        emit(
            &mut *conn,
            "vendor_document.expiring",
            &v,
            json!({ "documentId": doc, "title": title, "validUntil": on.to_string() }),
        )
        .await?;
        out.push(VendorReminder {
            vendor_id: vendor,
            link: link(&v),
            vendor: v.name.clone(),
            org_name: v.org_name.clone(),
            kind: "document_expiring".into(),
            document: Some(title),
            on,
            recipient: v.owner_id.map(|o| format!("user:{o}")),
        });
    }
    Ok(out)
}

async fn emit(
    conn: &mut PgConnection,
    kind: &'static str,
    v: &Vendor,
    extra: serde_json::Value,
) -> GrcResult<()> {
    let mut payload = json!({ "vendorId": v.id, "directoryVendorId": v.vendor_id, "vendor": v.name,
        "ownerId": v.owner_id, "link": link(v) });
    if let (Some(p), serde_json::Value::Object(e)) = (payload.as_object_mut(), extra) {
        p.extend(e);
    }
    outbox::emit(
        conn,
        DomainEvent {
            event_type: kind,
            org_id: Some(v.org_id),
            subject_type: "grc_vendor",
            subject_id: v.id,
            payload,
        },
    )
    .await?;
    Ok(())
}

/// The assessment on its vendor's page: the Risk tab, at its organization.
fn link(v: &Vendor) -> String {
    format!("/vendors/{}?tab=risk&org={}", v.vendor_id, v.org_id)
}

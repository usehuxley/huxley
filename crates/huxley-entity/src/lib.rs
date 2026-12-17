//! Extensions every entity shares (design doc §8): **custom fields** (typed,
//! per entity type, optionally scoped to an org subtree, values stored as
//! JSONB on the entity row), **tags**, and **attachments** (bytes in object
//! storage, metadata in Postgres).
//!
//! An entity type opts in by being listed in [`TYPES`] with its table (which
//! must have `id` and a `custom_fields jsonb` column) and a way to find its
//! owning org, which decides RLS and permissions. Organizations come first;
//! modules add theirs.
//!
//! The workflow engine's items (workflows, forms, scripts, snippets,
//! datasets, reports, widgets, shared dashboards…) and engine projects take
//! tags only: they're listed in
//! [`TAG_ONLY`], not [`TYPES`].

pub mod attachments;
pub mod custom_fields;
pub mod picklists;
pub mod tags;

use serde::Serialize;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

/// An entity type that supports custom fields and tags.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EntityType {
    pub key: &'static str,
    pub label: &'static str,
    #[serde(skip)]
    table: &'static str,
}

pub const ORGANIZATION: &str = "organization";
/// A contact (the `crm` module).
pub const CONTACT: &str = "contact";
/// A site (the `crm` module).
pub const SITE: &str = "site";
/// A ticket (the `servicedesk` module).
pub const TICKET: &str = "ticket";
/// An asset (the `cmdb` module).
pub const ASSET: &str = "asset";
/// A development story (the `development` module).
pub const DEV_STORY: &str = "dev_story";

/// A workflow (tags only).
pub const WORKFLOW: &str = "workflow";
/// A form (tags only).
pub const FORM: &str = "form";
/// A script in the library (tags only).
pub const SCRIPT: &str = "script";
/// A snippet (tags only).
pub const SNIPPET: &str = "snippet";
/// A dataset (tags only).
pub const DATASET: &str = "dataset";
/// A report (tags only).
pub const REPORT: &str = "report";
/// A report block (tags only).
pub const REPORT_BLOCK: &str = "report_block";
/// A dashboard widget (tags only).
pub const WIDGET: &str = "widget";
/// A shared dashboard (tags only; personal dashboards take none).
pub const DASHBOARD: &str = "dashboard";
/// An engine project, grouping engine items (tags only).
pub const ENGINE_PROJECT: &str = "engine_project";

pub const TYPES: &[EntityType] = &[
    EntityType {
        key: ORGANIZATION,
        label: "Organization",
        table: "organizations",
    },
    EntityType {
        key: CONTACT,
        label: "Contact",
        table: "crm_contacts",
    },
    EntityType {
        key: SITE,
        label: "Site",
        table: "crm_sites",
    },
    EntityType {
        key: TICKET,
        label: "Ticket",
        table: "sd_tickets",
    },
    EntityType {
        key: ASSET,
        label: "Asset",
        table: "assets",
    },
    EntityType {
        key: DEV_STORY,
        label: "Development story",
        table: "dev_stories",
    },
];

/// Record types that take tags but not custom fields or attachments: the
/// workflow engine's items. Their tables have `id` and `org_id`.
pub const TAG_ONLY: &[EntityType] = &[
    EntityType {
        key: WORKFLOW,
        label: "Workflow",
        table: "workflows",
    },
    EntityType {
        key: FORM,
        label: "Form",
        table: "forms",
    },
    EntityType {
        key: SCRIPT,
        label: "Script",
        table: "scripts",
    },
    EntityType {
        key: SNIPPET,
        label: "Snippet",
        table: "snippets",
    },
    EntityType {
        key: DATASET,
        label: "Dataset",
        table: "datasets",
    },
    EntityType {
        key: REPORT,
        label: "Report",
        table: "reports",
    },
    EntityType {
        key: REPORT_BLOCK,
        label: "Report block",
        table: "report_blocks",
    },
    EntityType {
        key: WIDGET,
        label: "Widget",
        table: "widgets",
    },
    EntityType {
        key: DASHBOARD,
        label: "Dashboard",
        table: "dashboards",
    },
    EntityType {
        key: ENGINE_PROJECT,
        label: "Engine project",
        table: "engine_projects",
    },
];

/// The feature module an entity type belongs to (`None`: the core).
pub fn module_of(entity_type: &str) -> Option<&'static str> {
    match entity_type {
        CONTACT | SITE => Some("crm"),
        TICKET => Some("servicedesk"),
        ASSET => Some("cmdb"),
        DEV_STORY => Some("development"),
        _ => None,
    }
}

pub fn entity_type(key: &str) -> EntityResult<&'static EntityType> {
    TYPES
        .iter()
        .find(|t| t.key == key)
        .ok_or_else(|| EntityError::UnknownEntityType(key.to_owned()))
}

/// A record type that takes tags: one of [`TYPES`] or [`TAG_ONLY`].
pub fn taggable(key: &str) -> EntityResult<&'static EntityType> {
    TYPES
        .iter()
        .chain(TAG_ONLY)
        .find(|t| t.key == key)
        .ok_or_else(|| EntityError::UnknownEntityType(key.to_owned()))
}

#[derive(Debug, thiserror::Error)]
pub enum EntityError {
    #[error("unknown entity type `{0}`")]
    UnknownEntityType(String),
    #[error("not found")]
    NotFound,
    #[error("{field}: {message}")]
    Invalid { field: String, message: String },
    #[error("a field with this key already exists")]
    KeyTaken,
    #[error("a tag with this name already exists")]
    TagNameTaken,
    #[error("the file is larger than the {0} MB limit")]
    TooLarge(u64),
    #[error(transparent)]
    Storage(#[from] huxley_storage::StorageError),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl EntityError {
    pub(crate) fn invalid(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.into(),
            message: message.into(),
        }
    }
}

pub type EntityResult<T> = Result<T, EntityError>;

/// An entity's owning org: its id and ltree path. For permission checks and
/// RLS. Run in system scope (the caller checks access first).
pub async fn owning_org(
    conn: &mut PgConnection,
    entity_type: &str,
    id: Uuid,
) -> EntityResult<(Uuid, String)> {
    let ty = taggable(entity_type)?;
    let row: Option<(Uuid, String)> = match ty.key {
        ORGANIZATION => {
            sqlx::query_as("SELECT id, path::text FROM organizations WHERE id = $1")
                .bind(id)
                .fetch_optional(conn)
                .await?
        }
        CONTACT | SITE | TICKET | ASSET | DEV_STORY | WORKFLOW | FORM | SCRIPT | SNIPPET
        | DATASET | REPORT | REPORT_BLOCK | WIDGET | ENGINE_PROJECT => {
            let table = ty.table;
            sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT o.id, o.path::text FROM {table} r JOIN organizations o ON o.id = r.org_id \
                  WHERE r.id = $1"
            )))
            .bind(id)
            .fetch_optional(conn)
            .await?
        }
        // A personal dashboard is its owner's alone: it takes no tags.
        DASHBOARD => sqlx::query_as(
            "SELECT o.id, o.path::text FROM dashboards r JOIN organizations o ON o.id = r.org_id \
                  WHERE r.id = $1 AND r.owner_user_id IS NULL",
        )
        .bind(id)
        .fetch_optional(conn)
        .await?,
        other => return Err(EntityError::UnknownEntityType(other.to_owned())),
    };
    row.ok_or(EntityError::NotFound)
}

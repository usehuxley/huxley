//! Installs Huxley's built-in dashboards and their widgets at the root
//! organization (ADR-134, sc-165), and resets them to what Huxley ships.
//!
//! [`ensure`] adds any that are missing and updates those nobody has
//! changed since Huxley last installed them; a changed one keeps its
//! changes (Reset to Built-In takes what ships now). It's quick when
//! everything is in place, so it runs when the API starts and whenever
//! dashboards are listed or a built-in one is asked for by key (the API,
//! and workflows sending a built-in dashboard).

use crate::store::{self, ItemDetails, Kind, NewItem};
use huxley_analytics::builtin::{self, Installed};
use huxley_analytics::dashboards::{self, DashboardDetails, DashboardInput, DashboardSpec};
use huxley_core::{RequestContext, Via};
use huxley_db::folders::{self, FolderKind};
use huxley_db::{OrgScope, begin_scoped};
use serde_json::Value as Json;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// The System folder the built-in widgets and dashboards are filed in.
const FOLDER: &str = "Dashboards";

type Failed = Box<dyn std::error::Error + Send + Sync>;

fn spec_json(spec: &impl serde::Serialize) -> Json {
    serde_json::to_value(spec).unwrap_or(Json::Null)
}

/// Everything shipped is installed as shipped (or changed here since).
fn current<T>(
    shipped: &[T],
    installed: &std::collections::BTreeMap<String, Installed>,
    key: impl Fn(&T) -> &str,
    spec: impl Fn(&T) -> Json,
) -> bool {
    shipped.iter().all(|s| {
        installed
            .get(key(s))
            .is_some_and(|i| i.shipped.as_ref() == Some(&spec(s)))
    })
}

/// Installs or updates the built-in dashboards and widgets, in its own
/// transaction (as the system).
///
/// # Errors
/// The database's.
pub async fn ensure(db: &PgPool) -> Result<(), Failed> {
    let mut tx = begin_scoped(db, &OrgScope::System).await?;
    ensure_in(&mut tx).await?;
    tx.commit().await?;
    Ok(())
}

/// [`ensure`] in a transaction (of any scope: it acts on every
/// organization's, and puts the scope back).
///
/// # Errors
/// The database's.
pub async fn ensure_in(conn: &mut PgConnection) -> Result<(), Failed> {
    let prev = dashboards::widen(&mut *conn).await?;
    let done = install(&mut *conn).await;
    dashboards::restore(&mut *conn, prev).await?;
    done
}

async fn install(conn: &mut PgConnection) -> Result<(), Failed> {
    let (widgets, boards) = builtin::catalog();
    let up_to_date = |w: &_, d: &_| {
        current(&widgets, w, |x| x.key.as_str(), |x| spec_json(&x.spec))
            && current(&boards, d, |x| x.key.as_str(), |x| spec_json(&x.spec))
    };
    if up_to_date(
        &builtin::installed(&mut *conn, true).await?,
        &builtin::installed(&mut *conn, false).await?,
    ) && unfiled(&mut *conn).await?.is_empty()
    {
        return Ok(());
    }
    let root: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM organizations WHERE parent_id IS NULL")
            .fetch_optional(&mut *conn)
            .await?;
    let Some(root) = root else { return Ok(()) };
    // One at a time; then look again, in case another did it meanwhile.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('huxley.builtin_dashboards'))")
        .execute(&mut *conn)
        .await?;
    let installed_widgets = builtin::installed(&mut *conn, true).await?;
    let installed_boards = builtin::installed(&mut *conn, false).await?;
    if up_to_date(&installed_widgets, &installed_boards) {
        return file_dashboards(&mut *conn).await;
    }
    let ctx = RequestContext::system(Via::System);
    for w in &widgets {
        let spec = spec_json(&w.spec);
        match installed_widgets.get(&w.key) {
            None => add_widget(&mut *conn, &ctx, root, &w.key, &w.name, &spec).await?,
            Some(i) if i.shipped.as_ref() != Some(&spec) => {
                if i.unchanged() {
                    store::publish_spec(
                        &mut *conn,
                        &ctx,
                        Kind::Widget,
                        i.id,
                        &spec,
                        Some("Updated by Huxley"),
                    )
                    .await?;
                }
                shipped(&mut *conn, "widgets", i.id, &spec).await?;
            }
            Some(_) => {}
        }
    }
    for d in &boards {
        let spec = spec_json(&d.spec);
        match installed_boards.get(&d.key) {
            None => {
                add_dashboard(&mut *conn, &ctx, root, d).await?;
            }
            Some(i) if i.shipped.as_ref() != Some(&spec) => {
                if i.unchanged() {
                    dashboards::publish_spec(
                        &mut *conn,
                        &ctx,
                        i.id,
                        &d.spec,
                        Some("Updated by Huxley"),
                    )
                    .await?;
                }
                shipped(&mut *conn, "dashboards", i.id, &spec).await?;
            }
            Some(_) => {}
        }
    }
    file_dashboards(&mut *conn).await
}

/// The built-in dashboards not yet in their System folder: (id,
/// organization).
async fn unfiled(conn: &mut PgConnection) -> sqlx::Result<Vec<(Uuid, Uuid)>> {
    sqlx::query_as("SELECT id, org_id FROM dashboards WHERE builtin IS NOT NULL AND NOT system")
        .fetch_all(conn)
        .await
}

/// Files the built-in dashboards in the dashboards' System → Dashboards
/// folder, as built-in items (sc-171): they stay there and don't join
/// engine projects. Those installed before dashboards had folders are
/// filed the next time this runs.
async fn file_dashboards(conn: &mut PgConnection) -> Result<(), Failed> {
    for (id, org) in unfiled(&mut *conn).await? {
        folders::file_installed(
            &mut *conn,
            FolderKind::Dashboard,
            id,
            org,
            true,
            FOLDER,
            true,
        )
        .await?;
    }
    Ok(())
}

/// Records what Huxley installed for an item (`table`: widgets or
/// dashboards).
async fn shipped(conn: &mut PgConnection, table: &str, id: Uuid, spec: &Json) -> sqlx::Result<()> {
    let sql = if table == "widgets" {
        "UPDATE widgets SET builtin_spec = $2 WHERE id = $1"
    } else {
        "UPDATE dashboards SET builtin_spec = $2 WHERE id = $1"
    };
    sqlx::query(sql).bind(id).bind(spec).execute(conn).await?;
    Ok(())
}

/// A key at the root that's free: `key`, else `key-builtin` (none: both
/// are taken by things made here, which then stand in for it).
async fn free_key(
    conn: &mut PgConnection,
    table: &str,
    root: Uuid,
    key: &str,
) -> sqlx::Result<Option<String>> {
    for candidate in [key.to_owned(), format!("{key}-builtin")] {
        let sql = if table == "widgets" {
            "SELECT EXISTS (SELECT 1 FROM widgets WHERE org_id = $1 AND key = $2)"
        } else {
            "SELECT EXISTS (SELECT 1 FROM dashboards WHERE org_id = $1 AND key = $2)"
        };
        let taken: bool = sqlx::query_scalar(sql)
            .bind(root)
            .bind(&candidate)
            .fetch_one(&mut *conn)
            .await?;
        if !taken {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

async fn add_widget(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    root: Uuid,
    key: &str,
    name: &str,
    spec: &Json,
) -> Result<(), Failed> {
    let Some(free) = free_key(&mut *conn, "widgets", root, key).await? else {
        // Both taken by widgets made here: they stand in for it.
        return Ok(());
    };
    let input = NewItem {
        key: free,
        name: name.to_owned(),
        description: None,
        spec: spec.clone(),
    };
    let item = store::create(&mut *conn, ctx, Kind::Widget, root, &input).await?;
    let id = item.summary.id;
    store::publish(&mut *conn, ctx, Kind::Widget, id, Some("Built in")).await?;
    sqlx::query("UPDATE widgets SET builtin = $2, builtin_spec = $3 WHERE id = $1")
        .bind(id)
        .bind(key)
        .bind(spec)
        .execute(&mut *conn)
        .await?;
    folders::file_installed(&mut *conn, FolderKind::Widget, id, root, true, FOLDER, true).await?;
    Ok(())
}

async fn add_dashboard(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    root: Uuid,
    d: &builtin::BuiltinDashboard,
) -> Result<(), Failed> {
    let Some(free) = free_key(&mut *conn, "dashboards", root, &d.key).await? else {
        return Ok(());
    };
    let input = DashboardInput {
        name: d.name.clone(),
        description: Some(d.description.clone()),
        spec: Some(d.spec.clone()),
    };
    let made = dashboards::create(&mut *conn, ctx, root, None, Some(&free), &input).await?;
    sqlx::query("UPDATE dashboards SET builtin = $2, builtin_spec = $3, module = $4 WHERE id = $1")
        .bind(made.id.parse::<Uuid>()?)
        .bind(&d.key)
        .bind(spec_json(&d.spec))
        .bind(d.module.as_deref())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Whether a built-in dashboard's published version differs from what
/// Huxley ships now.
pub fn dashboard_changed(key: &str, published: &DashboardSpec) -> bool {
    builtin::dashboard(key).is_some_and(|b| b.spec != *published)
}

/// Publishes what Huxley ships for the built-in dashboard `id` (`key`) as
/// its next version, with the shipped name and description. `Ok(false)`:
/// Huxley doesn't ship it any more.
///
/// # Errors
/// The database's.
pub async fn reset_dashboard(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    key: &str,
) -> Result<bool, Failed> {
    let Some(b) = builtin::dashboard(key) else {
        return Ok(false);
    };
    dashboards::publish_spec(&mut *conn, ctx, id, &b.spec, Some("Reset to built-in")).await?;
    dashboards::update_details(
        &mut *conn,
        ctx,
        id,
        &DashboardDetails {
            name: b.name.clone(),
            description: Some(b.description.clone()),
            portal: None,
            shared: None,
        },
    )
    .await?;
    shipped(&mut *conn, "dashboards", id, &spec_json(&b.spec)).await?;
    Ok(true)
}

/// Publishes what Huxley ships for the built-in widget `id` (`key`) as its
/// next version, with the shipped name. `Ok(false)`: Huxley doesn't ship
/// it any more.
///
/// # Errors
/// The database's.
pub async fn reset_widget(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    id: Uuid,
    key: &str,
) -> Result<bool, Failed> {
    let Some(b) = builtin::widget(key) else {
        return Ok(false);
    };
    let spec = spec_json(&b.spec);
    store::publish_spec(
        &mut *conn,
        ctx,
        Kind::Widget,
        id,
        &spec,
        Some("Reset to built-in"),
    )
    .await?;
    store::update_details(
        &mut *conn,
        ctx,
        Kind::Widget,
        id,
        &ItemDetails {
            name: b.name.clone(),
            description: None,
        },
    )
    .await?;
    shipped(&mut *conn, "widgets", id, &spec).await?;
    Ok(true)
}

//! Instance-wide marketing settings: the consent mode, how fast campaign
//! email goes out, tracking, and the footer of every campaign email.

use huxley_core::RequestContext;
use huxley_db::audit::{self, AuditRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::{MarketingError, MarketingResult, invalid};

/// Who campaign email may go to.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ConsentMode {
    /// Everyone who hasn't opted out.
    #[default]
    OptOut,
    /// Only contacts who opted in.
    OptIn,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingSettings)]
pub struct Settings {
    pub consent_mode: ConsentMode,
    /// Campaign emails sent per minute, at most.
    pub send_rate: i32,
    /// Count opens with a tracking image.
    pub track_opens: bool,
    /// Count clicks by sending links through Huxley.
    pub track_clicks: bool,
    /// Shown at the end of every campaign email, e.g. a postal address.
    pub footer: String,
    pub version: i32,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = MarketingSettingsInput)]
pub struct SettingsInput {
    pub consent_mode: ConsentMode,
    pub send_rate: i32,
    #[serde(default)]
    pub track_opens: bool,
    #[serde(default)]
    pub track_clicks: bool,
    #[serde(default)]
    pub footer: String,
    pub version: i32,
}

pub async fn get(conn: &mut PgConnection) -> MarketingResult<Settings> {
    Ok(sqlx::query_as(
        "SELECT consent_mode, send_rate, track_opens, track_clicks, footer, version FROM marketing_settings",
    )
    .fetch_one(conn)
    .await?)
}

pub async fn update(
    conn: &mut PgConnection,
    ctx: &RequestContext,
    input: &SettingsInput,
) -> MarketingResult<Settings> {
    if !(1..=6000).contains(&input.send_rate) {
        return invalid("sendRate", "1 to 6000 a minute");
    }
    let footer = input.footer.trim();
    if footer.chars().count() > 1000 {
        return invalid("footer", "at most 1000 characters");
    }
    let done = sqlx::query(
        "UPDATE marketing_settings SET consent_mode = $2, send_rate = $3, track_opens = $4, \
            track_clicks = $5, footer = $6, version = version + 1, updated_by = $7, updated_at = now() \
          WHERE version = $1",
    )
    .bind(input.version)
    .bind(input.consent_mode)
    .bind(input.send_rate)
    .bind(input.track_opens)
    .bind(input.track_clicks)
    .bind(footer)
    .bind(ctx.actor.id())
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(MarketingError::VersionConflict);
    }
    audit::record(
        &mut *conn,
        ctx,
        AuditRecord::new("marketing.settings_changed").details(json!({
            "consentMode": input.consent_mode,
            "sendRate": input.send_rate,
            "trackOpens": input.track_opens,
            "trackClicks": input.track_clicks,
        })),
    )
    .await?;
    get(conn).await
}

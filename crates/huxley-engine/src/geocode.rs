//! Site address lookup (sc-259): finds where saved sites are, in the
//! background, with the Nominatim-compatible geocoder set in Settings →
//! Maps (OpenStreetMap's Nominatim by default). An address that isn't
//! found as one line is tried again by its parts (sc-295).
//!
//! Nominatim's usage policy asks for at most one request a second and a
//! User-Agent that names the application; results are kept on the site, so
//! an address is looked up once. The one-a-second limit is the instance's,
//! across processes (`crm_map_settings.last_geocode_at`). Requests go
//! through the egress policy, so a geocoder on a private network needs
//! `engine.egress.private_hosts`.

use std::time::Duration;

use huxley_crm::maps::{self, Outcome, PendingSite};
use huxley_db::{OrgScope, begin_scoped};
use tokio_util::sync::CancellationToken;

use crate::{Engine, EngineError, EngineResult};

/// Names Huxley, not anyone using it (no email address or instance name).
pub const USER_AGENT: &str = concat!(
    "Huxley/",
    env!("CARGO_PKG_VERSION"),
    " (site maps; +https://usehuxley.io)"
);

/// The gap between two requests, a little over Nominatim's one a second.
const MIN_GAP_MS: i64 = 1100;
/// Answers are small: one place.
const MAX_BYTES: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

/// What one pass did.
#[derive(Debug, PartialEq, Eq)]
enum Pass {
    /// Looked a site up: there may be more.
    Looked,
    /// Another process sent a request just now.
    Busy,
    /// Nothing due, or lookup is off.
    Idle,
}

/// Looks up pending sites until shut down. Any number of processes may run
/// it.
pub async fn run_geocoder(engine: Engine, shutdown: CancellationToken) {
    loop {
        let wait = match geocode_once(&engine).await {
            Ok(Pass::Looked | Pass::Busy) => Duration::from_millis(MIN_GAP_MS as u64),
            Ok(Pass::Idle) => Duration::from_secs(3),
            Err(e) => {
                tracing::warn!(error = %e, "site address lookup failed");
                Duration::from_secs(30)
            }
        };
        tokio::select! {
            () = shutdown.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
    }
}

/// One pass of [`run_geocoder`]: looks up at most one due site. `true`
/// when a request was sent. (For tests.)
pub async fn geocode_next(engine: &Engine) -> EngineResult<bool> {
    Ok(geocode_once(engine).await? == Pass::Looked)
}

async fn geocode_once(engine: &Engine) -> EngineResult<Pass> {
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    let crm = |e: huxley_crm::CrmError| EngineError::Document(e.to_string());
    let Some(geocoder) = maps::geocoder_url(&mut tx).await.map_err(crm)? else {
        return Ok(Pass::Idle);
    };
    let Some(site) = maps::next_pending(&mut tx).await.map_err(crm)? else {
        return Ok(Pass::Idle);
    };
    if !maps::take_slot(&mut tx, MIN_GAP_MS).await.map_err(crm)? {
        return Ok(Pass::Busy);
    }
    // The slot is taken once this commits; the site's row lock goes too, so
    // the lookup doesn't hold up someone saving it.
    tx.commit().await?;

    let outcome = lookup(engine, &geocoder, &site).await;
    let mut tx = begin_scoped(engine.db(), &OrgScope::System).await?;
    maps::record_outcome(&mut tx, &site, outcome)
        .await
        .map_err(crm)?;
    tx.commit().await?;
    Ok(Pass::Looked)
}

/// Asks the geocoder where `site` is: its address as one line, then, when
/// that finds nothing, by parts (street, city, region, postal code), in
/// the next one-a-second slot.
async fn lookup(engine: &Engine, geocoder: &str, site: &PendingSite) -> Outcome {
    let outcome = ask(engine, geocoder, site, &site.nominatim_params()).await;
    if outcome != Outcome::NotFound {
        return outcome;
    }
    let Some(parts) = site.nominatim_structured_params() else {
        return outcome;
    };
    if !wait_for_slot(engine).await {
        // Busy for long: say not found rather than hold the site.
        return outcome;
    }
    ask(engine, geocoder, site, &parts).await
}

/// Waits (a few seconds at most) for the instance's next request slot.
async fn wait_for_slot(engine: &Engine) -> bool {
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(MIN_GAP_MS as u64)).await;
        let Ok(mut tx) = begin_scoped(engine.db(), &OrgScope::System).await else {
            return false;
        };
        let taken = maps::take_slot(&mut tx, MIN_GAP_MS).await.unwrap_or(false);
        if tx.commit().await.is_err() {
            return false;
        }
        if taken {
            return true;
        }
    }
    false
}

async fn ask(
    engine: &Engine,
    geocoder: &str,
    site: &PendingSite,
    params: &[(&'static str, String)],
) -> Outcome {
    match request(engine, geocoder, params).await {
        Ok(body) => match maps::parse_nominatim(&body) {
            Ok(Some((lat, lon))) => Outcome::Found(lat, lon),
            Ok(None) => Outcome::NotFound,
            Err(e) => {
                tracing::warn!(site = %site.id, error = %e, "the geocoder's answer wasn't usable");
                Outcome::Error
            }
        },
        Err(e) => {
            tracing::warn!(site = %site.id, error = %e, "site address lookup failed");
            Outcome::Error
        }
    }
}

async fn request(
    engine: &Engine,
    geocoder: &str,
    params: &[(&'static str, String)],
) -> Result<serde_json::Value, String> {
    let mut url = reqwest::Url::parse(geocoder).map_err(|e| e.to_string())?;
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in params {
            query.append_pair(key, value);
        }
    }
    engine
        .egress
        .policy
        .check_url(&url)
        .map_err(|b| b.to_string())?;
    let mut response = engine
        .egress
        .client
        .get(url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/json")
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|e| crate::egress::blocked_reason(&e).unwrap_or_else(|| e.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the geocoder responded {}", status.as_u16()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err(format!("the answer is larger than {MAX_BYTES} bytes"));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "the geocoder didn't answer with JSON".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_agent_names_only_huxley() {
        assert!(USER_AGENT.starts_with("Huxley/"));
        assert!(!USER_AGENT.contains('@'));
    }
}

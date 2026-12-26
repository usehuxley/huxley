//! What Cosmos DB and Table Storage share: HMAC request signing with an
//! account key and the request date. And Microsoft Entra app tokens
//! (client credentials) for `auth: entra`, which Azure SQL, Azure
//! Database for PostgreSQL and MySQL and Azure Cache for Redis use too.

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use hmac::{Hmac, KeyInit, Mac};
use huxley_integrations::database::{self as db, Credential};
use serde_json::Value as Json;
use sha2::Sha256;
use zeroize::Zeroizing;

use super::Target;
use super::nosql::Ctx;
use crate::Engine;
use crate::walk::error;

/// An Entra access token, kept until shortly before it expires (and when
/// that is).
#[derive(Clone)]
pub(crate) struct Token(Zeroizing<String>, Instant);

/// Scopes for Entra tokens, by service.
pub(crate) const SQL_SCOPE: &str = "https://database.windows.net/.default";
/// Azure Database for PostgreSQL and MySQL.
pub(crate) const OSS_RDBMS_SCOPE: &str = "https://ossrdbms-aad.database.windows.net/.default";
pub(crate) const REDIS_SCOPE: &str = "https://redis.azure.com/.default";
/// The most a token endpoint's answer may be.
const MAX_TOKEN_ANSWER: usize = 64 * 1024;

/// The Entra sign-in host by default.
const AUTHORITY: &str = "https://login.microsoftonline.com";

/// The connection's `auth` setting, if it has one that fits its engine.
pub(crate) fn chosen(target: &Target) -> Result<Option<Credential>, Json> {
    let engine = target.profile.engine;
    let chosen = match target.settings[db::AUTH_SETTING].as_str().map(str::trim) {
        None | Some("") => return Ok(None),
        Some(text) => Credential::parse(text).ok_or_else(|| {
            error(
                "connection",
                format!("the connection's auth {text:?} isn't key, sas, entra or iam"),
            )
        })?,
    };
    if !chosen.fits(engine) {
        return Err(error(
            "connection",
            format!(
                "{} signs in with auth {}, not {chosen:?}",
                engine.label(),
                Credential::allowed(engine)
            ),
        ));
    }
    Ok(Some(chosen))
}

/// How a cloud store's connection signs in: its `auth` setting, the key
/// by default.
pub(crate) fn credential(ctx: &Ctx<'_>) -> Result<Credential, Json> {
    let chosen = chosen(ctx.target)?.unwrap_or(Credential::Key);
    if ctx.target.password.is_empty() && !ctx.target.server_identity {
        return Err(error(
            "connection",
            "the connection has no key, token or secret",
        ));
    }
    Ok(chosen)
}

/// The account key, decoded.
pub(crate) fn account_key(ctx: &Ctx<'_>) -> Result<Zeroizing<Vec<u8>>, Json> {
    B64.decode(ctx.target.password.trim().as_bytes())
        .map(Zeroizing::new)
        .map_err(|_| error("connection", "the account key isn't base64"))
}

/// Base64 of HMAC-SHA256 of `text` with `key`.
pub(crate) fn sign(key: &[u8], text: &str) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(text.as_bytes());
    B64.encode(mac.finalize().into_bytes())
}

/// Now, as HTTP dates are written (`Tue, 01 Nov 1994 08:12:31 GMT`).
pub(crate) fn http_date() -> String {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let now = time::OffsetDateTime::now_utc();
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        DAYS[usize::from(now.weekday().number_days_from_monday())],
        now.day(),
        MONTHS[usize::from(u8::from(now.month())) - 1],
        now.year(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

/// An Entra access token for `scope`, from the server's managed identity
/// (`identity: server`, see [`super::identity`]) or the connection's app (client
/// ID as the user name, secret as the password, `tenant` setting), and
/// until when it's good. Asked for through the engine's egress-checked
/// HTTP client (not the database's, whose CA may be its own).
pub(crate) async fn entra_token(
    engine: &Engine,
    target: &Target,
    scope: &str,
) -> Result<(Zeroizing<String>, Instant), Json> {
    let key = target.pool_key();
    if let Some(token) = engine.databases.tokens.get(&key, scope) {
        return Ok((token.0, token.1));
    }
    if target.server_identity {
        let (token, lifetime) = super::identity::azure_token(engine, scope).await?;
        return Ok(keep_token(engine, &key, scope, token, lifetime));
    }
    if target.password.is_empty() {
        return Err(error(
            "connection",
            "auth entra needs the app's client secret as the password",
        ));
    }
    let settings = &target.settings;
    let tenant = settings[db::TENANT_SETTING]
        .as_str()
        .map(str::trim)
        .filter(|t| {
            !t.is_empty()
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
        })
        .ok_or_else(|| {
            error(
                "connection",
                "auth entra needs the connection's tenant (directory) ID",
            )
        })?;
    let authority = settings[db::AUTHORITY_SETTING]
        .as_str()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .unwrap_or(AUTHORITY)
        .trim_end_matches('/');
    if target.username.trim().is_empty() {
        return Err(error(
            "connection",
            "auth entra needs the app's client ID as the user name",
        ));
    }
    let url = format!("{authority}/{tenant}/oauth2/v2.0/token");
    let form = [
        ("grant_type", "client_credentials"),
        ("client_id", target.username.trim()),
        ("client_secret", target.password.as_str()),
        ("scope", scope),
    ];
    let encoded = Zeroizing::new(
        form.iter()
            .map(|(k, v)| format!("{k}={}", super::nosql::segment(v)))
            .collect::<Vec<_>>()
            .join("&"),
    );
    let (status, body) = token_call(engine, &url, encoded.as_str()).await?;
    let answer: Json = serde_json::from_slice(&body).unwrap_or(Json::Null);
    if !status.is_success() {
        let said = answer["error_description"]
            .as_str()
            .or_else(|| answer["error"].as_str())
            .unwrap_or_default()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect::<String>();
        return Err(error(
            "auth",
            super::scrub(
                &format!("Microsoft Entra refused the app's sign-in ({status}): {said}"),
                target,
            ),
        ));
    }
    let token = answer["access_token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| error("auth", "Microsoft Entra didn't give a token"))?;
    let token = Zeroizing::new(token.to_owned());
    let lifetime = answer["expires_in"].as_u64().unwrap_or(300);
    Ok(keep_token(engine, &key, scope, token, lifetime))
}

/// A token good for `lifetime` seconds, kept until five minutes before it
/// expires; and until when it's good.
fn keep_token(
    engine: &Engine,
    key: &super::PoolKey,
    scope: &str,
    token: Zeroizing<String>,
    lifetime: u64,
) -> (Zeroizing<String>, Instant) {
    let until = Instant::now() + Duration::from_secs(lifetime);
    if lifetime > 360 {
        engine.databases.tokens.put(
            key,
            scope,
            Token(token.clone(), until),
            Duration::from_secs(lifetime - 300),
        );
    }
    (token, until)
}

/// Posts the token request (a form) under the egress policy, and reads
/// the answer within a small limit.
pub(crate) async fn token_call(
    engine: &Engine,
    url: &str,
    form: &str,
) -> Result<(reqwest::StatusCode, Vec<u8>), Json> {
    let fail = |e: &reqwest::Error| {
        let text = e.to_string();
        if let Some(blocked) = crate::egress::blocked_reason(e) {
            error("egress", blocked)
        } else if e.is_timeout() {
            error("timeout", "Microsoft Entra didn't answer in time")
        } else {
            error(
                "connection",
                format!(
                    "can't reach Microsoft Entra: {}",
                    text.chars().take(300).collect::<String>()
                ),
            )
        }
    };
    let request = engine
        .egress
        .client
        .post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .timeout(Duration::from_secs(30))
        .body(form.to_owned())
        .build()
        .map_err(|e| fail(&e))?;
    engine
        .egress
        .policy
        .check_url(request.url())
        .map_err(|blocked| error("egress", blocked.0))?;
    let mut response = engine
        .egress
        .client
        .execute(request)
        .await
        .map_err(|e| fail(&e))?;
    let status = response.status();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| fail(&e))? {
        if body.len() + chunk.len() > MAX_TOKEN_ANSWER {
            return Err(error("auth", "Microsoft Entra's answer is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_are_hmac_sha256_in_base64() {
        // RFC 4231, test case 2.
        assert_eq!(
            sign(b"Jefe", "what do ya want for nothing?"),
            B64.encode(hex_bytes(
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
            ))
        );
        let date = http_date();
        assert!(date.ends_with(" GMT") && date.len() == 29, "{date}");
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }
}

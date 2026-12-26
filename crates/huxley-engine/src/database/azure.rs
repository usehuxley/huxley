//! What Cosmos DB and Table Storage share: HMAC request signing with an
//! account key, the request date, and Microsoft Entra app tokens
//! (client credentials) for `auth: entra`.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use hmac::{Hmac, KeyInit, Mac};
use huxley_integrations::database::{self as db, Credential};
use serde_json::Value as Json;
use sha2::Sha256;
use zeroize::Zeroizing;

use super::nosql::Ctx;
use crate::walk::error;

/// An Entra access token, kept until shortly before it expires.
#[derive(Clone)]
pub(crate) struct Token(Zeroizing<String>);

/// The Entra sign-in host by default.
const AUTHORITY: &str = "https://login.microsoftonline.com";

/// How the connection signs in: its `auth` setting, the key by default.
pub(crate) fn credential(ctx: &Ctx<'_>) -> Result<Credential, Json> {
    let engine = ctx.target.profile.engine;
    let chosen = match ctx.target.settings[db::AUTH_SETTING].as_str() {
        None | Some("") => Credential::Key,
        Some(text) => Credential::parse(text).ok_or_else(|| {
            error(
                "connection",
                format!("the connection's auth {text:?} isn't key, sas or entra"),
            )
        })?,
    };
    if !chosen.fits(engine) {
        return Err(error(
            "connection",
            format!("{} doesn't sign in with auth {chosen:?}", engine.label()),
        ));
    }
    if ctx.target.password.is_empty() {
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

/// An Entra access token for `scope`, from the connection's app (client
/// ID as the user name, secret as the password, `tenant` setting).
pub(crate) async fn entra_token(ctx: &Ctx<'_>, scope: &str) -> Result<Zeroizing<String>, Json> {
    let key = ctx.target.pool_key();
    if let Some(token) = ctx.engine.databases.tokens.get(&key, scope) {
        return Ok(token.0);
    }
    let settings = &ctx.target.settings;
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
    if ctx.target.username.trim().is_empty() {
        return Err(error(
            "connection",
            "auth entra needs the app's client ID as the user name",
        ));
    }
    let url = format!("{authority}/{tenant}/oauth2/v2.0/token");
    let form = [
        ("grant_type", "client_credentials"),
        ("client_id", ctx.target.username.trim()),
        ("client_secret", ctx.target.password.as_str()),
        ("scope", scope),
    ];
    let encoded = Zeroizing::new(
        form.iter()
            .map(|(k, v)| format!("{k}={}", super::nosql::segment(v)))
            .collect::<Vec<_>>()
            .join("&"),
    );
    let req = ctx
        .http
        .post(&url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(encoded.as_str().to_owned());
    let (status, _, body) = ctx.send(req).await?;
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
                ctx.target,
            ),
        ));
    }
    let token = answer["access_token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| error("auth", "Microsoft Entra didn't give a token"))?;
    let token = Zeroizing::new(token.to_owned());
    let lifetime = answer["expires_in"].as_u64().unwrap_or(300);
    // Kept until five minutes before it expires.
    if lifetime > 360 {
        ctx.engine.databases.tokens.put(
            &key,
            scope,
            Token(token.clone()),
            Duration::from_secs(lifetime - 300),
        );
    }
    Ok(token)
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

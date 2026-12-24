//! The `feed.read` step: an RSS, Atom or JSON feed, fetched with a GET
//! through the `http.request` machinery (egress policy, size limit, error
//! kinds) and read into `{ feed, items }` by [`huxley_expr::feed`].

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value as Json, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::egress::Egress;
use crate::walk::error;

/// What feed servers answer with, feeds first.
const ACCEPT: &str = "application/rss+xml, application/atom+xml, application/feed+json, \
     application/rdf+xml;q=0.9, application/xml;q=0.8, text/xml;q=0.8, */*;q=0.5";

const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 1000;

/// What the step was asked for, after its expressions ran.
#[derive(Debug)]
pub(crate) struct Spec {
    url: String,
    since: Option<OffsetDateTime>,
    limit: usize,
}

/// Reads the feed. `Ok` holds the step's output; `Err` a step error:
/// `feed` when the response isn't a feed, else as `http.request` fails.
pub(crate) async fn read(egress: &Egress, input: &Json) -> Result<Json, Json> {
    let (spec, http) = http_request(input)?;
    let response = crate::http::request(egress, &http).await?;
    interpret(&response, &spec)
}

impl crate::Engine {
    /// Reads a feed as the `feed.read` step does, for a feed poll trigger:
    /// `input` is the step's (`url`, `etag`, `last_modified`, `limit`…).
    /// `Err` holds a step error.
    pub async fn read_feed(&self, input: &Json) -> Result<Json, Json> {
        read(&self.egress, input).await
    }

    /// The variables and decrypted secrets a run in `org_id` would see,
    /// for a trigger whose settings are expressions (a feed poll's
    /// headers).
    pub async fn org_variables(
        &self,
        conn: &mut sqlx::PgConnection,
        org_id: uuid::Uuid,
    ) -> huxley_variables::VariableResult<huxley_variables::RunVariables> {
        huxley_variables::for_run(conn, &self.crypto, org_id).await
    }
}

fn text(value: &Json) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The spec and the `http.request` input that fetches the feed.
pub(crate) fn http_request(input: &Json) -> Result<(Spec, Json), Json> {
    let url = text(&input["url"])
        .ok_or_else(|| error("definition", "the feed's url is empty"))?
        .to_owned();
    let since = match &input["since"] {
        Json::Null => None,
        Json::String(s) if s.trim().is_empty() => None,
        Json::String(s) => Some(OffsetDateTime::parse(s.trim(), &Rfc3339).map_err(|_| {
            error(
                "definition",
                format!("since must be an RFC 3339 time, such as 2026-12-01T00:00:00Z, not {s:?}"),
            )
        })?),
        other => {
            return Err(error(
                "definition",
                format!("since must be an RFC 3339 time, not {other}"),
            ));
        }
    };
    let limit = match &input["limit"] {
        Json::Null => DEFAULT_LIMIT,
        value => value
            .as_u64()
            .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| {
                error(
                    "definition",
                    format!("limit must be a number from 1 to {MAX_LIMIT}"),
                )
            })?,
    };
    let mut headers = Map::new();
    if let Some(given) = input["headers"].as_object() {
        for (name, value) in given {
            let value = match value {
                Json::String(s) => s.clone(),
                Json::Null => continue,
                other => other.to_string(),
            };
            headers.insert(name.clone(), Json::String(value));
        }
    }
    if !headers.keys().any(|k| k.eq_ignore_ascii_case("accept")) {
        headers.insert("Accept".into(), ACCEPT.into());
    }
    if let Some(etag) = text(&input["etag"]) {
        headers.insert("If-None-Match".into(), etag.into());
    }
    if let Some(at) = text(&input["last_modified"]) {
        headers.insert("If-Modified-Since".into(), at.into());
    }
    let http = json!({ "method": "GET", "url": url, "headers": headers });
    Ok((Spec { url, since, limit }, http))
}

/// The response body's bytes, as the server sent them (`http.request`
/// keeps text as a string, other bytes as base64, and parses JSON).
fn bytes(body: &Json) -> Vec<u8> {
    match body {
        Json::Null => Vec::new(),
        Json::String(s) => s.clone().into_bytes(),
        Json::Object(o) if o.len() == 1 && o.contains_key("base64") => o["base64"]
            .as_str()
            .and_then(|b| STANDARD.decode(b).ok())
            .unwrap_or_default(),
        other => serde_json::to_vec(other).unwrap_or_default(),
    }
}

/// When an item came out: published, else updated.
fn when(item: &Json) -> Option<OffsetDateTime> {
    [&item["published"], &item["updated"]]
        .into_iter()
        .find_map(|t| t.as_str())
        .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
}

/// The step's output from an `http.request` result.
pub(crate) fn interpret(response: &Json, spec: &Spec) -> Result<Json, Json> {
    let status = response["status"].as_u64().unwrap_or_default();
    let headers = &response["headers"];
    let etag = headers.get("etag").cloned().unwrap_or(Json::Null);
    let last_modified = headers.get("last-modified").cloned().unwrap_or(Json::Null);
    if status == 304 {
        return Ok(json!({
            "feed": null, "items": [], "total": 0, "truncated": false, "latest": null,
            "not_modified": true, "status": status,
            "etag": etag, "last_modified": last_modified,
        }));
    }
    let parsed =
        huxley_expr::feed::parse(&bytes(&response["body"]), Some(&spec.url)).map_err(|e| {
            let mut failure = error("feed", format!("the response {e}"));
            failure["status"] = json!(status);
            failure
        })?;
    let all = parsed["items"].as_array().cloned().unwrap_or_default();
    let latest = all
        .iter()
        .filter_map(when)
        .max()
        .and_then(|t| t.format(&Rfc3339).ok());
    let mut items: Vec<Json> = all
        .into_iter()
        .filter(|item| match (spec.since, when(item)) {
            (Some(since), Some(at)) => at > since,
            _ => true,
        })
        .collect();
    let total = items.len();
    items.truncate(spec.limit);
    Ok(json!({
        "feed": parsed["feed"],
        "items": items,
        "total": total,
        "truncated": total > spec.limit,
        "latest": latest,
        "not_modified": false,
        "status": status,
        "etag": etag,
        "last_modified": last_modified,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<rss version="2.0"><channel><title>T</title><link>https://x.example/</link>
<item><title>New</title><guid>3</guid><pubDate>Tue, 22 Dec 2026 09:00:00 GMT</pubDate></item>
<item><title>Old</title><guid>2</guid><pubDate>Sun, 20 Dec 2026 09:00:00 GMT</pubDate></item>
<item><title>Undated</title><guid>1</guid></item>
</channel></rss>"#;

    fn reply(status: u64, body: &Json) -> Json {
        json!({ "status": status,
                "headers": { "content-type": "application/rss+xml", "etag": "\"v2\"",
                             "last-modified": "Tue, 22 Dec 2026 09:00:00 GMT" },
                "body": body })
    }

    fn spec(input: &Json) -> Spec {
        http_request(input).unwrap().0
    }

    #[test]
    fn the_request_is_a_conditional_get() {
        let (_, http) = http_request(&json!({
            "url": "https://x.example/feed",
            "etag": "\"v1\"",
            "last_modified": "Mon, 21 Dec 2026 00:00:00 GMT",
            "headers": { "Authorization": "Bearer t" }
        }))
        .unwrap();
        assert_eq!(http["method"], "GET");
        assert_eq!(http["headers"]["If-None-Match"], "\"v1\"");
        assert_eq!(
            http["headers"]["If-Modified-Since"],
            "Mon, 21 Dec 2026 00:00:00 GMT"
        );
        assert_eq!(http["headers"]["Authorization"], "Bearer t");
        assert_eq!(http["headers"]["Accept"], ACCEPT);
        // Empty values (a first run with nothing stored) send nothing.
        let (_, plain) = http_request(
            &json!({ "url": "https://x.example/feed", "etag": null, "last_modified": "" }),
        )
        .unwrap();
        assert!(plain["headers"].get("If-None-Match").is_none());
        assert!(plain["headers"].get("If-Modified-Since").is_none());
    }

    #[test]
    fn mistakes_in_the_step_are_definition_errors() {
        for input in [
            json!({ "url": " " }),
            json!({ "url": "https://x.example", "since": "yesterday" }),
            json!({ "url": "https://x.example", "since": 5 }),
            json!({ "url": "https://x.example", "limit": 0 }),
            json!({ "url": "https://x.example", "limit": 5000 }),
        ] {
            assert_eq!(http_request(&input).unwrap_err()["kind"], "definition");
        }
        assert_eq!(
            spec(&json!({ "url": "https://x.example", "limit": "5" })).limit,
            5
        );
    }

    #[test]
    fn items_and_feed_are_the_output() {
        let out = interpret(
            &reply(200, &json!(RSS)),
            &spec(&json!({ "url": "https://x.example/f" })),
        )
        .unwrap();
        assert_eq!(out["feed"]["title"], "T");
        assert_eq!(out["items"].as_array().unwrap().len(), 3);
        assert_eq!(out["total"], 3);
        assert_eq!(out["truncated"], false);
        assert_eq!(out["latest"], "2026-12-22T09:00:00Z");
        assert_eq!(out["not_modified"], false);
        assert_eq!(out["etag"], "\"v2\"");
        assert_eq!(out["last_modified"], "Tue, 22 Dec 2026 09:00:00 GMT");
    }

    #[test]
    fn since_and_limit_narrow_the_items() {
        let input = json!({ "url": "https://x.example/f", "since": "2026-12-21T00:00:00Z" });
        let out = interpret(&reply(200, &json!(RSS)), &spec(&input)).unwrap();
        let ids: Vec<_> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].clone())
            .collect();
        // The old item is dropped; the undated one is kept.
        assert_eq!(ids, [json!("3"), json!("1")]);
        // `latest` is over the whole feed, for the next run's `since`.
        assert_eq!(out["latest"], "2026-12-22T09:00:00Z");

        let limited = interpret(
            &reply(200, &json!(RSS)),
            &spec(&json!({ "url": "https://x.example/f", "limit": 1 })),
        )
        .unwrap();
        assert_eq!(limited["items"].as_array().unwrap().len(), 1);
        assert_eq!(limited["total"], 3);
        assert_eq!(limited["truncated"], true);
    }

    #[test]
    fn not_modified_has_no_items() {
        let out = interpret(
            &reply(304, &Json::Null),
            &spec(&json!({ "url": "https://x.example/f" })),
        )
        .unwrap();
        assert_eq!(out["not_modified"], true);
        assert_eq!(out["items"], json!([]));
        assert_eq!(out["etag"], "\"v2\"");
    }

    #[test]
    fn bodies_come_back_as_sent() {
        // Latin-1 bytes (not UTF-8) arrive as base64 and decode per the prolog.
        let mut latin = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><rss version=\"2.0\"><channel><title>Caf"
            .to_vec();
        latin.push(0xE9);
        latin.extend_from_slice(b"</title></channel></rss>");
        let body = json!({ "base64": STANDARD.encode(&latin) });
        let out = interpret(
            &reply(200, &body),
            &spec(&json!({ "url": "https://x.example/f" })),
        )
        .unwrap();
        assert_eq!(out["feed"]["title"], "Café");
        // A JSON Feed that http.request parsed as JSON.
        let jsonfeed = json!({ "version": "https://jsonfeed.org/version/1.1", "title": "J",
                               "items": [{ "id": "9", "content_text": "x" }] });
        let out = interpret(
            &reply(200, &jsonfeed),
            &spec(&json!({ "url": "https://x.example/f" })),
        )
        .unwrap();
        assert_eq!(out["items"][0]["id"], "9");
    }

    #[test]
    fn a_page_that_isnt_a_feed_fails() {
        let failure = interpret(
            &reply(200, &json!("<html><body>Hello</body></html>")),
            &spec(&json!({ "url": "https://x.example/f" })),
        )
        .unwrap_err();
        assert_eq!(failure["kind"], "feed");
        assert_eq!(failure["status"], 200);
    }
}

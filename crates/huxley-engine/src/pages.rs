//! Following pages (ADR-128): `all_pages` on `integration.action`, and
//! `paginate` on `http.request` and `graphql.request`, collect every page's
//! items; `each_page` fetches one page per step attempt (see
//! [`crate::walk`]), carrying where the next page is in the journal.
//!
//! A next-page URL must stay on the first request's origin (for an action,
//! the connection's own server), so its credentials never go anywhere else.

use huxley_hwf::{PageStyle, Pagination};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::egress::Egress;
use crate::walk::error;

/// Pages followed when the step doesn't say: collecting them, or one at a
/// time with `each_page`.
pub(crate) const DEFAULT_MAX_PAGES: u64 = 20;
pub(crate) const DEFAULT_EACH_PAGE: u64 = 1000;

/// Appended to a step's id for the journal records of its page fetches:
/// `list#page[3]` is the fourth page of `list`. Step ids can't hold `#`.
pub(crate) const PAGE_SUFFIX: &str = "#page";

pub(crate) fn at_path<'a>(value: &'a Json, path: Option<&str>) -> Option<&'a Json> {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return Some(value);
    };
    // A key may itself contain dots (`@odata.nextLink`): try it whole first.
    if let Some(found) = value.get(path) {
        return Some(found);
    }
    path.split('.').try_fold(value, |v, key| match v {
        Json::Array(items) => items.get(key.parse::<usize>().ok()?),
        _ => v.get(key),
    })
}

/// Sets `value` at a dotted path, making objects on the way.
fn set_path(target: &mut Json, path: &str, value: Json) {
    let mut current = target;
    for key in path.split('.') {
        if !current.is_object() {
            *current = json!({});
        }
        current = &mut current[key];
    }
    *current = value;
}

fn truthy(value: Option<&Json>) -> bool {
    match value {
        None | Some(Json::Null) => false,
        Some(Json::Bool(b)) => *b,
        Some(Json::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Json::String(s)) => !s.is_empty() && !s.eq_ignore_ascii_case("false"),
        Some(Json::Array(a)) => !a.is_empty(),
        Some(Json::Object(o)) => !o.is_empty(),
    }
}

fn number(value: Option<&Json>) -> Option<u64> {
    match value? {
        Json::Number(n) => n.as_u64(),
        Json::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn origin(url: &str) -> Option<(String, String, u16)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    Some((
        parsed.scheme().to_owned(),
        parsed.host_str()?.to_ascii_lowercase(),
        parsed.port_or_known_default()?,
    ))
}

/// The `rel="next"` URL of a `Link` header.
fn link_next(header: &str) -> Option<String> {
    header.split(',').find_map(|part| {
        let (url, params) = part.split_once(';')?;
        let is_next = params.split(';').any(|p| {
            p.trim()
                .replace(' ', "")
                .eq_ignore_ascii_case("rel=\"next\"")
                || p.trim().eq_ignore_ascii_case("rel=next")
        });
        is_next.then(|| {
            url.trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_owned()
        })
    })
}

/// Where the next page is. Journaled between `each_page` fetches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Next {
    /// Fetch this URL as it is.
    Url(String),
    /// Set this query parameter.
    Query { param: String, value: Json },
    /// Set this field of the JSON body (a dotted path).
    Body { field: String, value: Json },
}

/// One page's items, and where the next one is (`None`: the last page).
#[derive(Debug, PartialEq)]
pub(crate) struct Page {
    pub items: Vec<Json>,
    pub next: Option<Next>,
}

/// Readies the first request: the page size, the first page's number, and
/// the extra headers.
pub(crate) fn first(spec: &mut Json, p: &Pagination) {
    for (name, value) in &p.headers {
        spec["headers"][name] = json!(value);
    }
    match p.style {
        PageStyle::Offset => {
            if let (Some(limit), Some(size)) = (&p.limit_param, p.page_size) {
                spec["query"][limit] = json!(size);
            }
        }
        PageStyle::Page => {
            if let Some(param) = &p.param
                && number(spec["query"].get(param)).is_none()
            {
                spec["query"][param] = json!(p.start.unwrap_or(1));
            }
            if let (Some(size_param), Some(size)) = (&p.size_param, p.page_size) {
                spec["query"][size_param] = json!(size);
            }
        }
        _ => {}
    }
}

/// Points `spec` at the next page. A URL must be on `home`'s origin.
pub(crate) fn apply(spec: &mut Json, next: &Next, home: &str) -> Result<(), Json> {
    match next {
        Next::Url(url) => {
            if origin(url).is_none() || origin(url) != origin(home) {
                return Err(error(
                    "pagination",
                    format!("the next page {url:?} isn't on the connection's server"),
                ));
            }
            spec["url"] = json!(url);
            spec["query"] = json!({});
        }
        Next::Query { param, value } => spec["query"][param] = value.clone(),
        Next::Body { field, value } => set_path(&mut spec["body"], field, value.clone()),
    }
    Ok(())
}

/// Reads a response (`{status, headers, body}`) to the request `spec`: the
/// page's items and where the next page is.
pub(crate) fn read(p: &Pagination, spec: &Json, response: &Json) -> Result<Page, Json> {
    let body = &response["body"];
    let items = at_path(body, p.items())
        .and_then(Json::as_array)
        .ok_or_else(|| {
            error(
                "pagination",
                format!(
                    "the page has no list at {}",
                    p.items().unwrap_or("the body")
                ),
            )
        })?
        .clone();
    let count = items.len() as u64;
    let path = |path: &Option<String>| at_path(body, path.as_deref().filter(|s| !s.is_empty()));
    let stop = p.has_more.is_some() && !truthy(path(&p.has_more))
        || p.stop_when.is_some() && truthy(path(&p.stop_when));
    let cursor_next = |cursor: Option<&Json>, default_field: Option<&str>| {
        let value = cursor.filter(|c| match c {
            Json::String(s) => !s.is_empty(),
            Json::Number(_) => true,
            _ => false,
        })?;
        let field = p
            .body_field
            .as_deref()
            .or(default_field.filter(|_| p.param.is_none()));
        match (&p.param, field) {
            (Some(param), _) => {
                // The same cursor again would never end.
                (spec["query"].get(param) != Some(value)).then(|| Next::Query {
                    param: param.clone(),
                    value: value.clone(),
                })
            }
            (None, Some(field)) => {
                (at_path(&spec["body"], Some(field)) != Some(value)).then(|| Next::Body {
                    field: field.to_owned(),
                    value: value.clone(),
                })
            }
            (None, None) => None,
        }
    };
    let next = match p.style {
        PageStyle::NextUrl => path(&p.next)
            .and_then(Json::as_str)
            .filter(|u| !u.is_empty() && Some(*u) != spec["url"].as_str())
            .map(|u| Next::Url(u.to_owned())),
        PageStyle::LinkHeader => response["headers"]["link"]
            .as_str()
            .and_then(link_next)
            .map(Next::Url),
        PageStyle::Cursor => cursor_next(path(&p.cursor), None),
        PageStyle::Relay => {
            let info = path(&p.page_info);
            if info.is_some_and(|i| i["hasNextPage"] == json!(true)) {
                cursor_next(info.map(|i| &i["endCursor"]), Some("variables.after"))
            } else {
                None
            }
        }
        PageStyle::Offset => {
            let (Some(param), Some(size)) = (&p.param, p.page_size) else {
                return Err(error("pagination", "offset needs param and page_size"));
            };
            let at = number(spec["query"].get(param)).unwrap_or(0) + u64::from(size);
            let total = number(path(&p.total));
            (count >= u64::from(size) && count > 0 && total.is_none_or(|t| at < t)).then(|| {
                Next::Query {
                    param: param.clone(),
                    value: json!(at),
                }
            })
        }
        PageStyle::Page => {
            let Some(param) = &p.param else {
                return Err(error("pagination", "page needs param"));
            };
            let current = number(spec["query"].get(param)).unwrap_or(1);
            let total = number(path(&p.total_pages));
            let short = p.page_size.is_some_and(|size| count < u64::from(size));
            (count > 0 && !short && total.is_none_or(|t| current < t)).then(|| Next::Query {
                param: param.clone(),
                value: json!(current + 1),
            })
        }
    };
    Ok(Page {
        items,
        next: next.filter(|_| !stop),
    })
}

/// What a paged request is sent as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wire {
    /// `http.request` (and an action's call).
    Http,
    /// `graphql.request`: a response with errors fails it; `persisted`
    /// sends automatic persisted queries (sc-375).
    Graphql { persisted: bool },
}

/// Sends one request: for GraphQL, a response with errors fails it.
async fn send(egress: &Egress, spec: &Json, wire: Wire) -> Result<Json, Json> {
    match wire {
        Wire::Http => crate::http::request(egress, spec).await,
        Wire::Graphql { persisted } => {
            let response = crate::graphql::send(egress, spec, persisted).await?;
            crate::graphql::interpret(&response, false)?;
            Ok(response)
        }
    }
}

/// Fetches the page `next` points to (the first page when `None`) and
/// returns `{items, count, next}`.
pub(crate) async fn one_page(
    egress: &Egress,
    mut spec: Json,
    pagination: &Pagination,
    next: Option<&Next>,
    wire: Wire,
) -> Result<Json, Json> {
    let home = spec["url"].as_str().unwrap_or_default().to_owned();
    first(&mut spec, pagination);
    if let Some(next) = next {
        apply(&mut spec, next, &home)?;
    }
    let response = send(egress, &spec, wire).await?;
    let page = read(pagination, &spec, &response)?;
    Ok(json!({ "items": page.items, "count": page.items.len(), "next": page.next }))
}

/// Follows up to `max_pages` pages from the first request `spec`.
pub(crate) async fn all_pages(
    egress: &Egress,
    mut spec: Json,
    pagination: &Pagination,
    max_pages: u64,
    rate_limit: Option<(
        sqlx::PgPool,
        uuid::Uuid,
        huxley_integrations::overlay::RateLimit,
    )>,
    wire: Wire,
) -> Result<Json, Json> {
    let home = spec["url"].as_str().unwrap_or_default().to_owned();
    first(&mut spec, pagination);
    let mut items: Vec<Json> = Vec::new();
    let mut pages = 0;
    loop {
        // Every page after the first counts against the rate limit (the
        // first was counted before the call); wait for room, briefly.
        if pages > 0
            && let Some((db, connection, limit)) = &rate_limit
        {
            wait_for_room(db, *connection, *limit).await?;
        }
        let response = send(egress, &spec, wire).await?;
        pages += 1;
        let page = read(pagination, &spec, &response)?;
        items.extend(page.items);
        let Some(next) = page.next else {
            return Ok(json!({ "items": items, "pages": pages, "truncated": false }));
        };
        if pages >= max_pages {
            return Ok(json!({ "items": items, "pages": pages, "truncated": true }));
        }
        apply(&mut spec, &next, &home)?;
    }
}

/// `http.request` and `graphql.request`: one request; with `paginate`,
/// every page (`{items, pages, truncated}`); an `each_page` fetch (the input
/// has `page`), one page (`{items, count, next}`).
pub(crate) async fn request_step(egress: &Egress, input: &Json, wire: Wire) -> Result<Json, Json> {
    let Some(paginate) = input.get("paginate").filter(|p| p.is_object()) else {
        return match wire {
            Wire::Http => crate::http::request(egress, input).await,
            Wire::Graphql { persisted } => crate::graphql::request(egress, input, persisted).await,
        };
    };
    let graphql = wire != Wire::Http;
    let pagination: Pagination = serde_json::from_value(paginate.clone())
        .map_err(|e| error("definition", format!("paginate: {e}")))?;
    if let Err((field, message)) = pagination.check() {
        return Err(error("definition", format!("paginate.{field}: {message}")));
    }
    let spec = if graphql {
        crate::graphql::http_request(
            serde_json::from_value(input["request"].clone())
                .map_err(|e| error("definition", format!("invalid request: {e}")))?,
        )?
    } else {
        input["request"].clone()
    };
    if let Some(page) = input.get("page") {
        let next: Option<Next> = serde_json::from_value(page["next"].clone()).unwrap_or(None);
        return one_page(egress, spec, &pagination, next.as_ref(), wire).await;
    }
    let max_pages = input["max_pages"].as_u64().map_or(DEFAULT_MAX_PAGES, |n| {
        n.clamp(1, u64::from(huxley_hwf::MAX_PAGES))
    });
    all_pages(egress, spec, &pagination, max_pages, None, wire).await
}

/// Waits for the rate limit's next window, at most a minute in all.
async fn wait_for_room(
    db: &sqlx::PgPool,
    connection: uuid::Uuid,
    limit: huxley_integrations::overlay::RateLimit,
) -> Result<(), Json> {
    let give_up = time::OffsetDateTime::now_utc() + time::Duration::seconds(60);
    loop {
        match crate::rate::acquire(db, connection, limit).await {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(at)) if at <= give_up => {
                let wait =
                    (at - time::OffsetDateTime::now_utc()).max(time::Duration::milliseconds(10));
                tokio::time::sleep(wait.try_into().unwrap_or_default()).await;
            }
            Ok(Err(at)) => return Err(crate::action::rate_limited(at)),
            Err(e) => return Err(error("internal", e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(value: Json) -> Pagination {
        let p: Pagination = serde_json::from_value(value).unwrap();
        assert_eq!(p.check(), Ok(()));
        p
    }

    #[allow(clippy::needless_pass_by_value)]
    fn response(body: Json) -> Json {
        json!({ "status": 200, "headers": {}, "body": body })
    }

    #[test]
    fn link_headers_and_paths() {
        assert_eq!(
            link_next(
                r#"<https://api.x/items?page=2>; rel="next", <https://api.x/items?page=9>; rel="last""#
            ),
            Some("https://api.x/items?page=2".to_owned())
        );
        assert_eq!(link_next(r#"<https://api.x/a>; rel="prev""#), None);
        let body = json!({ "@odata.nextLink": "u", "data": { "list": [1] } });
        assert_eq!(at_path(&body, Some("@odata.nextLink")), Some(&json!("u")));
        assert_eq!(at_path(&body, Some("data.list")), Some(&json!([1])));
        assert_eq!(
            origin("https://a.example/x"),
            origin("https://A.example:443/y")
        );
        assert_ne!(
            origin("https://a.example/x"),
            origin("https://a.example.evil.com/x")
        );
    }

    #[test]
    fn page_numbers_stop_on_an_empty_or_short_page_or_the_total() {
        let pages = p(
            json!({ "style": "page", "param": "page", "page_size": 2, "size_param": "pageSize" }),
        );
        let mut spec = json!({ "url": "https://x/a" });
        first(&mut spec, &pages);
        assert_eq!(spec["query"], json!({ "page": 1, "pageSize": 2 }));
        let page = read(&pages, &spec, &response(json!([1, 2]))).unwrap();
        assert_eq!(
            page.next,
            Some(Next::Query {
                param: "page".into(),
                value: json!(2)
            })
        );
        apply(&mut spec, page.next.as_ref().unwrap(), "https://x/a").unwrap();
        assert_eq!(
            read(&pages, &spec, &response(json!([3]))).unwrap().next,
            None
        );
        // Without a page size, only an empty page ends it.
        let bare = p(json!({ "style": "page", "param": "p", "start": 0 }));
        let mut spec = json!({ "url": "https://x/a" });
        first(&mut spec, &bare);
        assert_eq!(spec["query"]["p"], 0);
        assert!(
            read(&bare, &spec, &response(json!([1])))
                .unwrap()
                .next
                .is_some()
        );
        assert_eq!(read(&bare, &spec, &response(json!([]))).unwrap().next, None);
        // At the total.
        let total = p(
            json!({ "style": "page", "param": "page", "total_pages": "meta.pages", "items": "data" }),
        );
        let spec = json!({ "url": "https://x/a", "query": { "page": 3 } });
        let body = json!({ "data": [1], "meta": { "pages": 3 } });
        assert_eq!(read(&total, &spec, &response(body)).unwrap().next, None);
    }

    #[test]
    fn offsets_stop_at_the_total() {
        let immy = p(
            json!({ "style": "offset", "param": "skip", "limit_param": "take",
                             "page_size": 2, "total": "count", "items": "results" }),
        );
        let mut spec = json!({ "url": "https://x/a" });
        first(&mut spec, &immy);
        assert_eq!(spec["query"], json!({ "take": 2 }));
        let body = json!({ "count": 4, "results": [1, 2] });
        let next = read(&immy, &spec, &response(body.clone()))
            .unwrap()
            .next
            .unwrap();
        assert_eq!(
            next,
            Next::Query {
                param: "skip".into(),
                value: json!(2)
            }
        );
        apply(&mut spec, &next, "https://x/a").unwrap();
        // A full page, but that's all of them.
        assert_eq!(read(&immy, &spec, &response(body)).unwrap().next, None);
    }

    #[test]
    fn cursors_in_the_body_and_relay_page_info() {
        let body_cursor = p(
            json!({ "style": "cursor", "cursor": "next", "body_field": "search.after", "items": "hits" }),
        );
        let mut spec = json!({ "url": "https://x/search", "method": "POST", "body": { "q": "x" } });
        let page = read(
            &body_cursor,
            &spec,
            &response(json!({ "hits": [1], "next": "c2" })),
        )
        .unwrap();
        let next = page.next.unwrap();
        apply(&mut spec, &next, "https://x/search").unwrap();
        assert_eq!(
            spec["body"],
            json!({ "q": "x", "search": { "after": "c2" } })
        );
        // The same cursor again would loop forever: it ends instead.
        assert_eq!(
            read(
                &body_cursor,
                &spec,
                &response(json!({ "hits": [1], "next": "c2" }))
            )
            .unwrap()
            .next,
            None
        );

        let relay = p(
            json!({ "style": "relay", "page_info": "data.issues.pageInfo", "items": "data.issues.nodes" }),
        );
        let spec = json!({ "url": "https://x/graphql", "body": { "query": "{}" } });
        let body = json!({ "data": { "issues": {
            "nodes": [1, 2], "pageInfo": { "endCursor": "Y3", "hasNextPage": true } } } });
        let page = read(&relay, &spec, &response(body)).unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(
            page.next,
            Some(Next::Body {
                field: "variables.after".into(),
                value: json!("Y3")
            })
        );
        let body = json!({ "data": { "issues": {
            "nodes": [3], "pageInfo": { "endCursor": "Y4", "hasNextPage": false } } } });
        assert_eq!(read(&relay, &spec, &response(body)).unwrap().next, None);
    }

    #[test]
    fn has_more_and_stop_when_work_with_any_style() {
        let stripe = p(
            json!({ "style": "cursor", "cursor": "last_id", "param": "starting_after",
                               "items": "data", "has_more": "has_more" }),
        );
        let spec = json!({ "url": "https://x/a" });
        let more = json!({ "data": [1], "last_id": "a", "has_more": true });
        assert!(
            read(&stripe, &spec, &response(more))
                .unwrap()
                .next
                .is_some()
        );
        let done = json!({ "data": [1], "last_id": "a", "has_more": false });
        assert_eq!(read(&stripe, &spec, &response(done)).unwrap().next, None);

        let links = p(json!({ "style": "link_header", "stop_when": "last" }));
        let mut r = response(json!({ "last": true }));
        r["body"] = json!([1]);
        r["headers"]["link"] = json!("<https://x/a?page=2>; rel=\"next\"");
        assert!(read(&links, &spec, &r).unwrap().next.is_some());
        let links = p(json!({ "style": "link_header", "items": "rows", "stop_when": "last" }));
        r["body"] = json!({ "rows": [1], "last": true });
        assert_eq!(read(&links, &spec, &r).unwrap().next, None);
    }

    #[test]
    fn next_urls_must_stay_home() {
        let mut spec = json!({ "url": "https://api.x/a", "query": { "q": 1 } });
        let elsewhere = Next::Url("https://evil.example/a?page=2".into());
        assert!(apply(&mut spec, &elsewhere, "https://api.x/a").is_err());
        apply(
            &mut spec,
            &Next::Url("https://api.x/a?page=2".into()),
            "https://api.x/a",
        )
        .unwrap();
        assert_eq!(spec["query"], json!({}));
        // Journaled as plain JSON.
        let next = Next::Query {
            param: "page".into(),
            value: json!(2),
        };
        let round: Next = serde_json::from_value(serde_json::to_value(&next).unwrap()).unwrap();
        assert_eq!(round, next);
    }
}

//! Guessing how a list action pages (ADR-128), from its spec or from one
//! real response.
//!
//! - [`from_spec`]: its query (or JSON body) parameters, such as `cursor`,
//!   `page` and `pageSize`, `offset` and `limit`, `$skip` and `$top`, and
//!   its response schema's fields, such as `@odata.nextLink`, `next`,
//!   `has_more` and `pageInfo`.
//! - [`from_response`]: a response's body and `Link` header, falling back
//!   to the spec for what the response can't show (which parameter to
//!   send).
//!
//! A guess is only a suggestion: the integration page shows it for a
//! person to confirm or adjust. The importer keeps a guess only when it's
//! [`Confidence::High`] (an unambiguous next-page link or `pageInfo`).

use serde::Serialize;
use serde_json::{Map, Value as Json};
use utoipa::ToSchema;

use crate::{Action, PageStyle, Pagination, ParamLocation};

/// How sure a guess is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Nothing points at paging, or only a hint.
    Low,
    /// The usual names for paging parameters, which are sometimes used for
    /// something else.
    Medium,
    /// A next-page link, a `Link` header or a `pageInfo`: paging, for sure.
    High,
}

/// A guess at an action's pagination, and why.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Guess {
    /// `None` when nothing suggests the action pages.
    pub pagination: Option<Pagination>,
    pub confidence: Confidence,
    /// What the guess is based on, in plain words.
    pub reasons: Vec<String>,
}

impl Guess {
    fn none(reason: &str) -> Self {
        Self {
            pagination: None,
            confidence: Confidence::Low,
            reasons: vec![reason.to_owned()],
        }
    }
}

/// A name without case or punctuation: `$skip` → `skip`,
/// `@odata.nextLink` → `odatanextlink`, `page_size` → `pagesize`.
fn norm(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

const CURSOR_PARAMS: &[&str] = &[
    "cursor",
    "after",
    "pagetoken",
    "nexttoken",
    "nextpagetoken",
    "continuationtoken",
    "startingafter",
    "skiptoken",
    "pagecursor",
    "nextcursor",
];
const PAGE_PARAMS: &[&str] = &["page", "pagenumber", "pageno", "pageindex", "pagenum"];
const SIZE_PARAMS: &[&str] = &[
    "pagesize",
    "perpage",
    "size",
    "limit",
    "pagelimit",
    "take",
    "top",
    "count",
];
const OFFSET_PARAMS: &[&str] = &["offset", "skip", "startindex", "start", "from"];
const LIMIT_PARAMS: &[&str] = &[
    "limit",
    "take",
    "top",
    "count",
    "maxresults",
    "pagesize",
    "size",
];

const NEXT_URL_FIELDS: &[&str] = &[
    "nextlink",
    "odatanextlink",
    "nextpageurl",
    "nexturl",
    "nextpagelink",
    "nexthref",
];
const CURSOR_FIELDS: &[&str] = &[
    "nextcursor",
    "cursor",
    "nextpagetoken",
    "nexttoken",
    "continuationtoken",
    "nextpagecursor",
];
const HAS_MORE_FIELDS: &[&str] = &["hasmore", "hasnext", "hasnextpage", "moreresults", "more"];
const TOTAL_FIELDS: &[&str] = &[
    "total",
    "count",
    "totalcount",
    "totalitems",
    "totalresults",
    "totalrecords",
    "odatacount",
];
const TOTAL_PAGES_FIELDS: &[&str] = &["totalpages", "pagecount", "lastpage", "numpages"];
const ITEM_FIELDS: &[&str] = &[
    "value", "data", "items", "results", "records", "entries", "list", "rows", "nodes", "edges",
    "elements", "content", "members",
];
/// Objects that hold paging details, searched below the top level.
const HOLDERS: &[&str] = &[
    "meta",
    "metadata",
    "links",
    "paging",
    "pagination",
    "responsemetadata",
    "page",
    "next",
    "cursors",
];

/// The action's parameters that could carry paging values: query
/// parameters, and top-level fields of a JSON body (for a cursor sent in
/// the body). `(name, in the body, schema)`.
fn params(action: &Action) -> Vec<(String, bool, Json)> {
    let schema = |name: &str| action.input_schema["properties"][name].clone();
    let mut out: Vec<(String, bool, Json)> = action
        .parameters
        .iter()
        .filter(|p| p.location == ParamLocation::Query)
        .map(|p| (p.name.clone(), false, schema(&p.name)))
        .collect();
    if action
        .body
        .as_ref()
        .is_some_and(|b| b.content_type.contains("json"))
        && let Some(fields) = action.input_schema["properties"]["body"]["properties"].as_object()
    {
        out.extend(
            fields
                .iter()
                .map(|(name, schema)| (name.clone(), true, schema.clone())),
        );
    }
    out
}

fn find_param<'a>(
    params: &'a [(String, bool, Json)],
    names: &[&str],
) -> Option<&'a (String, bool, Json)> {
    // In the list's order of preference.
    names
        .iter()
        .find_map(|n| params.iter().find(|(name, ..)| norm(name) == *n))
}

/// A page size for a size parameter: its schema's maximum (at most 1000),
/// else its default, else 100.
fn page_size(schema: &Json) -> u32 {
    let max = as_u32(&schema["maximum"]).filter(|n| (1..=1000).contains(n));
    let default = as_u32(&schema["default"]).filter(|n| (1..=1000).contains(n));
    max.or(default).unwrap_or(100)
}

fn as_u32(v: &Json) -> Option<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// Fields of a JSON schema: `(dotted path, schema)`, from the top level
/// down through the objects that usually hold paging details.
fn schema_fields(schema: &Json) -> Vec<(String, Json)> {
    fn visit(schema: &Json, prefix: &str, depth: usize, out: &mut Vec<(String, Json)>) {
        let Some(props) = properties(schema) else {
            return;
        };
        for (name, field) in &props {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}.{name}")
            };
            out.push((path.clone(), field.clone()));
            if depth < 2 && (HOLDERS.contains(&norm(name).as_str()) || norm(name) == "pageinfo") {
                visit(field, &path, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(schema, "", 0, &mut out);
    out
}

/// An object schema's properties, through `allOf` too.
fn properties(schema: &Json) -> Option<Map<String, Json>> {
    let mut props = schema["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for part in schema["allOf"].as_array().into_iter().flatten() {
        if let Some(more) = part["properties"].as_object() {
            props.extend(more.clone());
        }
    }
    (!props.is_empty()).then_some(props)
}

fn last(path: &str) -> String {
    norm(path.rsplit('.').next().unwrap_or(path))
}

fn is_array_schema(schema: &Json) -> bool {
    schema["type"] == "array"
        || schema["type"]
            .as_array()
            .is_some_and(|t| t.contains(&"array".into()))
}

/// Where the list is in a response shaped like `schema`.
fn items_in_schema(schema: &Json) -> Option<String> {
    if is_array_schema(schema) {
        return None;
    }
    let props = properties(schema)?;
    let arrays: Vec<&String> = props
        .iter()
        .filter(|(_, s)| is_array_schema(s))
        .map(|(k, _)| k)
        .collect();
    ITEM_FIELDS
        .iter()
        .find_map(|n| arrays.iter().find(|k| norm(k) == *n))
        .or_else(|| arrays.first())
        .map(|k| (*k).clone())
}

/// What the response schema says about paging.
#[derive(Default)]
struct Fields {
    next_url: Option<String>,
    next: Option<String>,
    cursor: Option<String>,
    has_more: Option<String>,
    page_info: Option<String>,
    total: Option<String>,
    total_pages: Option<String>,
}

fn fields_in_schema(schema: &Json) -> Fields {
    let mut f = Fields::default();
    for (path, field) in schema_fields(schema) {
        let name = last(&path);
        let parent = path.rsplit_once('.').map(|(p, _)| last(p));
        let is_string = field["type"] == "string" || field.get("type").is_none();
        if name == "pageinfo"
            && let Some(p) = properties(&field)
            && p.keys().any(|k| norm(k) == "endcursor")
            && p.keys().any(|k| norm(k) == "hasnextpage")
        {
            f.page_info.get_or_insert(path);
        } else if (NEXT_URL_FIELDS.contains(&name.as_str()) && is_string)
            || (name == "href" && parent.as_deref() == Some("next"))
        {
            f.next_url.get_or_insert(path);
        } else if name == "next" && is_string {
            let uri = field["format"]
                .as_str()
                .is_some_and(|f| f.starts_with("uri") || f == "url");
            if uri {
                f.next_url.get_or_insert(path);
            } else {
                f.next.get_or_insert(path);
            }
        } else if CURSOR_FIELDS.contains(&name.as_str()) && is_string {
            f.cursor.get_or_insert(path);
        } else if HAS_MORE_FIELDS.contains(&name.as_str()) && field["type"] == "boolean" {
            f.has_more.get_or_insert(path);
        } else if TOTAL_PAGES_FIELDS.contains(&name.as_str()) && field["type"] == "integer" {
            f.total_pages.get_or_insert(path);
        } else if TOTAL_FIELDS.contains(&name.as_str()) && field["type"] == "integer" {
            f.total.get_or_insert(path);
        }
    }
    f
}

/// Guesses from the spec: the action's parameters and its response schema.
/// `link_header`: whether the spec says a success response has a `Link`
/// header.
pub fn from_spec(action: &Action, link_header: bool) -> Guess {
    if action.graphql.is_some() {
        return graphql_from_spec(action);
    }
    let params = params(action);
    let schema = action.output_schema.clone().unwrap_or(Json::Null);
    let fields = fields_in_schema(&schema);
    let items = items_in_schema(&schema);
    guess(action, &params, &fields, items.as_ref(), link_header)
}

#[allow(clippy::too_many_lines)]
fn guess(
    action: &Action,
    params: &[(String, bool, Json)],
    fields: &Fields,
    items: Option<&String>,
    link_header: bool,
) -> Guess {
    let mut reasons = Vec::new();
    let cursor_param = find_param(params, CURSOR_PARAMS);
    let with = |mut p: Pagination| {
        p.items = items.cloned();
        p
    };
    let cursor_to = |p: &mut Pagination, param: &(String, bool, Json)| {
        if param.1 {
            p.body_field = Some(param.0.clone());
        } else {
            p.param = Some(param.0.clone());
        }
    };
    let (mut pagination, confidence) = if let Some(path) = &fields.page_info {
        let mut p = with(Pagination::new(PageStyle::Relay));
        p.page_info = Some(path.clone());
        if p.items.is_none() {
            // The connection's nodes, beside its pageInfo.
            let parent = path.rsplit_once('.').map_or("", |(p, _)| p);
            p.items = Some(if parent.is_empty() {
                "nodes".into()
            } else {
                format!("{parent}.nodes")
            });
        }
        reasons.push(format!(
            "the response has {path} with endCursor and hasNextPage"
        ));
        let confidence = if let Some(param) = cursor_param {
            cursor_to(&mut p, param);
            Confidence::High
        } else {
            p.param = Some("after".into());
            reasons.push("no cursor parameter in the spec: guessed after".into());
            Confidence::Medium
        };
        (Some(p), confidence)
    } else if let Some(path) = &fields.next_url {
        let mut p = with(Pagination::new(PageStyle::NextUrl));
        p.next = Some(path.clone());
        reasons.push(format!("the response gives the next page's URL in {path}"));
        (Some(p), Confidence::High)
    } else if link_header {
        reasons.push("the response has a Link header".into());
        (
            Some(with(Pagination::new(PageStyle::LinkHeader))),
            Confidence::High,
        )
    } else if let (Some(path), Some(param)) = (
        fields.cursor.as_ref().or(fields.next.as_ref()),
        cursor_param,
    ) {
        let mut p = with(Pagination::new(PageStyle::Cursor));
        p.cursor = Some(path.clone());
        cursor_to(&mut p, param);
        reasons.push(format!(
            "the response has a cursor in {path}, and the request a {} parameter",
            param.0
        ));
        (Some(p), Confidence::High)
    } else if let Some(path) = &fields.next {
        let mut p = with(Pagination::new(PageStyle::NextUrl));
        p.next = Some(path.clone());
        reasons.push(format!(
            "the response has {path}, which is usually the next page's URL"
        ));
        (Some(p), Confidence::Medium)
    } else if let Some(path) = &fields.cursor {
        let mut p = with(Pagination::new(PageStyle::Cursor));
        p.cursor = Some(path.clone());
        p.param = Some(last(path));
        reasons.push(format!(
            "the response has a cursor in {path}, but the spec has no parameter to send it back: check param"
        ));
        (Some(p), Confidence::Low)
    } else if let Some(param) = find_param(params, &["pageid"]) {
        let mut p = with(Pagination::new(PageStyle::LinkHeader));
        p.headers
            .insert("pagination-type".into(), "forward-only".into());
        reasons.push(format!(
            "the request has a {} parameter: forward-only paging (as ConnectWise PSA's), which follows the Link header",
            param.0
        ));
        (Some(p), Confidence::Medium)
    } else if let Some(param) = find_param(params, PAGE_PARAMS).filter(|p| !p.1) {
        let mut p = with(Pagination::new(PageStyle::Page));
        p.param = Some(param.0.clone());
        reasons.push(format!("the request has a {} parameter", param.0));
        if let Some(size) = find_param(params, SIZE_PARAMS).filter(|p| !p.1) {
            p.size_param = Some(size.0.clone());
            p.page_size = Some(page_size(&size.2));
            reasons.push(format!("and a {} parameter for the page size", size.0));
        }
        p.total_pages.clone_from(&fields.total_pages);
        (Some(p), Confidence::Medium)
    } else if let Some(param) = find_param(params, OFFSET_PARAMS).filter(|p| !p.1) {
        let mut p = with(Pagination::new(PageStyle::Offset));
        p.param = Some(param.0.clone());
        let limit = find_param(params, LIMIT_PARAMS).filter(|p| !p.1);
        p.page_size = Some(limit.map_or(100, |l| page_size(&l.2)));
        p.limit_param = limit.map(|l| l.0.clone());
        p.total.clone_from(&fields.total);
        reasons.push(match limit {
            Some(l) => format!("the request has {} and {} parameters", param.0, l.0),
            None => format!(
                "the request has a {} parameter, but none for the page size: check page_size",
                param.0
            ),
        });
        let confidence = if limit.is_some() {
            Confidence::Medium
        } else {
            Confidence::Low
        };
        (Some(p), confidence)
    } else {
        return Guess::none(if action.method.eq_ignore_ascii_case("get") {
            "nothing in the spec suggests this action pages"
        } else {
            "nothing in the spec suggests this action pages (list actions are usually GETs)"
        });
    };
    if let Some(p) = &mut pagination
        && p.style != PageStyle::Relay
        && let Some(path) = &fields.has_more
    {
        p.has_more = Some(path.clone());
        reasons.push(format!("it stops once {path} is false"));
    }
    if let Some(p) = &pagination
        && let Some(items) = &p.items
    {
        reasons.push(format!("each page's list is in {items}"));
    }
    Guess {
        pagination,
        confidence,
        reasons,
    }
}

/// What a real response says about paging: its body and headers
/// (`{ name: value }`, lower-case names). The spec fills in what a
/// response can't show, such as which parameter carries a cursor.
pub fn from_response(action: &Action, body: &Json, headers: &Json) -> Guess {
    if action.graphql.is_some() {
        return graphql_from_response(action, body);
    }
    let params = params(action);
    let items = items_in_body(body);
    let link_next = headers["link"]
        .as_str()
        .is_some_and(|l| l.to_ascii_lowercase().contains("rel=\"next\"") || l.contains("rel=next"));
    let mut fields = fields_in_body(body);
    // Totals and the like the spec names but this page doesn't show.
    let from_schema = fields_in_schema(action.output_schema.as_ref().unwrap_or(&Json::Null));
    fields.total = fields.total.or(from_schema.total);
    fields.total_pages = fields.total_pages.or(from_schema.total_pages);
    fields.has_more = fields.has_more.or(from_schema.has_more);
    let mut result = guess(action, &params, &fields, items.as_ref(), link_next);
    if link_next
        && result
            .pagination
            .as_ref()
            .is_some_and(|p| p.style == PageStyle::LinkHeader)
    {
        result.reasons[0] = "the response's Link header points to a next page".into();
    }
    if result.pagination.is_none() {
        result.reasons = vec![if body.is_array() || items_in_body(body).is_some() {
            "the response has a list, but nothing that points to a next page".into()
        } else {
            "the response doesn't look like a list".into()
        }];
    }
    result
}

// ------------------------------------------------- GraphQL operations

/// How deep below `data` a Relay connection's `pageInfo` is looked for.
const GRAPHQL_DEPTH: usize = 3;

/// A GraphQL operation's Relay paging from `page_info` (the dotted path
/// to a `pageInfo`, from the response's top) and the connection's fields.
/// The cursor goes in a variable: `after` by default (the engine's), else
/// the operation's own cursor variable.
fn graphql_relay(action: &Action, page_info: &str, has: impl Fn(&str) -> bool) -> Guess {
    let mut p = Pagination::new(PageStyle::Relay);
    p.page_info = Some(page_info.to_owned());
    let parent = page_info.rsplit_once('.').map_or("", |(p, _)| p);
    let sibling = |name: &str| {
        if parent.is_empty() {
            name.to_owned()
        } else {
            format!("{parent}.{name}")
        }
    };
    p.items = ["nodes", "edges"]
        .iter()
        .map(|n| sibling(n))
        .find(|path| has(path));
    let mut reasons = vec![format!(
        "the response has {page_info} with endCursor and hasNextPage"
    )];
    let variables: Vec<&String> = action.input_schema["properties"]
        .as_object()
        .map_or_default(|o| o.keys().collect());
    let cursor = CURSOR_PARAMS
        .iter()
        .find_map(|n| variables.iter().find(|v| norm(v) == *n));
    let confidence = match cursor {
        Some(v) if v.as_str() == "after" => Confidence::High,
        Some(v) => {
            p.body_field = Some(format!("variables.{v}"));
            Confidence::High
        }
        None => {
            reasons.push(
                "the operation has no cursor variable: add $after to its query to follow pages"
                    .into(),
            );
            Confidence::Medium
        }
    };
    Guess {
        pagination: Some(p),
        confidence,
        reasons,
    }
}

/// A GraphQL operation's paging from its document: the `paginate` it
/// was made with, else a `pageInfo` in its output schema.
fn graphql_from_spec(action: &Action) -> Guess {
    fn find(schema: &Json, prefix: &str, depth: usize) -> Option<String> {
        let props = properties(schema)?;
        for (name, field) in &props {
            let path = format!("{prefix}.{name}");
            if norm(name) == "pageinfo"
                && let Some(p) = properties(field)
                && p.keys().any(|k| norm(k) == "endcursor")
                && p.keys().any(|k| norm(k) == "hasnextpage")
            {
                return Some(path);
            }
        }
        if depth >= GRAPHQL_DEPTH {
            return None;
        }
        props
            .iter()
            .find_map(|(name, field)| find(field, &format!("{prefix}.{name}"), depth + 1))
    }
    if let Some(p) = &action.pagination {
        return Guess {
            pagination: Some(p.clone()),
            confidence: Confidence::High,
            reasons: vec!["the operation's document says how it pages".into()],
        };
    }
    let schema = action.output_schema.clone().unwrap_or(Json::Null);
    let data = &schema["properties"]["data"];
    match find(data, "data", 0) {
        Some(path) => {
            let at = |p: &str| {
                let mut s = &schema;
                for part in p.split('.') {
                    s = &s["properties"][part];
                }
                !s.is_null()
            };
            graphql_relay(action, &path, at)
        }
        None => Guess::none("the operation's output has no Relay pageInfo"),
    }
}

/// A GraphQL operation's paging from one real response: a Relay
/// connection's `pageInfo` under `data`.
fn graphql_from_response(action: &Action, body: &Json) -> Guess {
    fn find(value: &Json, prefix: &str, depth: usize) -> Option<String> {
        let object = value.as_object()?;
        for (name, field) in object {
            if norm(name) == "pageinfo"
                && field.get("endCursor").is_some()
                && field.get("hasNextPage").is_some()
            {
                return Some(format!("{prefix}.{name}"));
            }
        }
        if depth >= GRAPHQL_DEPTH {
            return None;
        }
        object
            .iter()
            .find_map(|(name, field)| find(field, &format!("{prefix}.{name}"), depth + 1))
    }
    match find(&body["data"], "data", 0) {
        Some(path) => {
            let at = |p: &str| {
                p.split('.')
                    .try_fold(body, |v, part| v.get(part))
                    .is_some_and(Json::is_array)
            };
            graphql_relay(action, &path, at)
        }
        None if body["data"].is_object() => Guess::none(
            "the response has no Relay pageInfo (endCursor and hasNextPage) in its data",
        ),
        None => Guess::none("the response has no data: is the query right?"),
    }
}

fn items_in_body(body: &Json) -> Option<String> {
    let object = body.as_object()?;
    let arrays: Vec<&String> = object
        .iter()
        .filter(|(_, v)| v.is_array())
        .map(|(k, _)| k)
        .collect();
    ITEM_FIELDS
        .iter()
        .find_map(|n| arrays.iter().find(|k| norm(k) == *n))
        .or_else(|| arrays.first())
        .map(|k| (*k).clone())
}

fn fields_in_body(body: &Json) -> Fields {
    fn visit(value: &Json, prefix: &str, depth: usize, f: &mut Fields) {
        let Some(object) = value.as_object() else {
            return;
        };
        for (name, field) in object {
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}.{name}")
            };
            let n = norm(name);
            let parent = prefix.rsplit('.').next().map(norm);
            let url = field
                .as_str()
                .is_some_and(|s| s.starts_with("https://") || s.starts_with("http://"));
            if n == "pageinfo"
                && field.get("endCursor").is_some()
                && field.get("hasNextPage").is_some()
            {
                f.page_info.get_or_insert(path.clone());
            } else if url
                && (NEXT_URL_FIELDS.contains(&n.as_str())
                    || n == "next"
                    || (n == "href" && parent.as_deref() == Some("next")))
            {
                f.next_url.get_or_insert(path.clone());
            } else if (CURSOR_FIELDS.contains(&n.as_str()) || n == "next")
                && field.as_str().is_some_and(|s| !s.is_empty())
            {
                f.cursor.get_or_insert(path.clone());
            } else if HAS_MORE_FIELDS.contains(&n.as_str()) && field.is_boolean() {
                f.has_more.get_or_insert(path.clone());
            } else if TOTAL_PAGES_FIELDS.contains(&n.as_str()) && field.is_u64() {
                f.total_pages.get_or_insert(path.clone());
            } else if TOTAL_FIELDS.contains(&n.as_str()) && field.is_u64() {
                f.total.get_or_insert(path.clone());
            }
            if depth < 2 && (HOLDERS.contains(&n.as_str()) || n == "pageinfo") {
                visit(field, &path, depth + 1, f);
            }
        }
    }
    let mut f = Fields::default();
    visit(body, "", 0, &mut f);
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn action(params: &[(&str, Json)], output: Json) -> Action {
        let mut properties = Map::new();
        for (name, schema) in params {
            properties.insert((*name).to_owned(), schema.clone());
        }
        Action {
            key: "list".into(),
            name: "List".into(),
            description: None,
            group: None,
            method: "GET".into(),
            path: "/things".into(),
            parameters: params
                .iter()
                .map(|(name, _)| crate::Parameter {
                    name: (*name).to_owned(),
                    location: ParamLocation::Query,
                    required: false,
                    description: None,
                })
                .collect(),
            body: None,
            input_schema: json!({ "type": "object", "properties": properties }),
            output_schema: Some(output),
            auth: Vec::new(),
            deprecated: false,
            hidden: false,
            pagination: None,
            graphql: None,
        }
    }

    fn style(guess: &Guess) -> Option<PageStyle> {
        guess.pagination.as_ref().map(|p| p.style)
    }

    #[test]
    fn odata_next_links_are_certain() {
        let a = action(
            &[("$top", json!({ "type": "integer" }))],
            json!({ "type": "object", "properties": {
                "value": { "type": "array", "items": {} },
                "@odata.nextLink": { "type": "string" } } }),
        );
        let g = from_spec(&a, false);
        assert_eq!(g.confidence, Confidence::High);
        let p = g.pagination.unwrap();
        assert_eq!(p.style, PageStyle::NextUrl);
        assert_eq!(p.next.as_deref(), Some("@odata.nextLink"));
        assert_eq!(p.items.as_deref(), Some("value"));
        assert_eq!(p.check(), Ok(()));
    }

    #[test]
    fn cursors_need_a_parameter_to_be_certain() {
        let output = json!({ "type": "object", "properties": {
            "data": { "type": "array" },
            "has_more": { "type": "boolean" },
            "meta": { "type": "object", "properties": { "next_cursor": { "type": "string" } } } } });
        let g = from_spec(&action(&[("cursor", json!({}))], output.clone()), false);
        assert_eq!(g.confidence, Confidence::High);
        let p = g.pagination.unwrap();
        assert_eq!(
            (
                p.style,
                p.cursor.as_deref(),
                p.param.as_deref(),
                p.has_more.as_deref()
            ),
            (
                PageStyle::Cursor,
                Some("meta.next_cursor"),
                Some("cursor"),
                Some("has_more")
            )
        );
        let g = from_spec(&action(&[], output), false);
        assert_eq!(g.confidence, Confidence::Low);
    }

    #[test]
    fn page_and_offset_parameters_are_likely() {
        // ConnectWise PSA: page and pageSize, a bare array.
        let cw = action(
            &[
                ("conditions", json!({})),
                ("page", json!({ "type": "integer" })),
                ("pageSize", json!({ "type": "integer", "maximum": 1000 })),
            ],
            json!({ "type": "array", "items": {} }),
        );
        let g = from_spec(&cw, false);
        assert_eq!(g.confidence, Confidence::Medium);
        let p = g.pagination.unwrap();
        assert_eq!(
            (
                p.style,
                p.param.as_deref(),
                p.size_param.as_deref(),
                p.page_size,
                p.items.as_deref()
            ),
            (
                PageStyle::Page,
                Some("page"),
                Some("pageSize"),
                Some(1000),
                None
            )
        );
        assert_eq!(p.check(), Ok(()));
        // With a Link header in the spec, that wins.
        assert_eq!(style(&from_spec(&cw, true)), Some(PageStyle::LinkHeader));

        // ImmyBot: skip and take, with a count.
        let immy = action(
            &[
                ("skip", json!({ "type": "integer" })),
                ("take", json!({ "type": "integer", "maximum": 1000 })),
            ],
            json!({ "type": "object", "properties": {
                "count": { "type": "integer" }, "results": { "type": "array" } } }),
        );
        let p = from_spec(&immy, false).pagination.unwrap();
        assert_eq!(
            (
                p.style,
                p.param.as_deref(),
                p.limit_param.as_deref(),
                p.total.as_deref(),
                p.items.as_deref()
            ),
            (
                PageStyle::Offset,
                Some("skip"),
                Some("take"),
                Some("count"),
                Some("results")
            )
        );
        assert_eq!(p.check(), Ok(()));

        // OData's $skip and $top.
        let odata = action(
            &[("$skip", json!({})), ("$top", json!({}))],
            json!({ "type": "object", "properties": { "value": { "type": "array" } } }),
        );
        let p = from_spec(&odata, false).pagination.unwrap();
        assert_eq!(
            (p.param.as_deref(), p.limit_param.as_deref(), p.page_size),
            (Some("$skip"), Some("$top"), Some(100))
        );
    }

    #[test]
    fn relay_page_info_and_nothing_at_all() {
        let a = action(
            &[("after", json!({}))],
            json!({ "type": "object", "properties": {
                "pageInfo": { "type": "object", "properties": {
                    "endCursor": { "type": "string" }, "hasNextPage": { "type": "boolean" } } },
                "nodes": { "type": "array" } } }),
        );
        let g = from_spec(&a, false);
        let p = g.pagination.unwrap();
        assert_eq!(
            (
                p.style,
                p.page_info.as_deref(),
                p.param.as_deref(),
                p.items.as_deref()
            ),
            (
                PageStyle::Relay,
                Some("pageInfo"),
                Some("after"),
                Some("nodes")
            )
        );
        assert_eq!(g.confidence, Confidence::High);

        let plain = action(&[("id", json!({}))], json!({ "type": "object" }));
        let g = from_spec(&plain, false);
        assert_eq!(g.pagination, None);
    }

    #[test]
    fn responses_show_what_specs_dont() {
        let a = action(&[("page", json!({})), ("pageSize", json!({}))], json!({}));
        // A Link header with rel=next.
        let g = from_response(
            &a,
            &json!([{ "id": 1 }]),
            &json!({ "link": "<https://x/a?page=2>; rel=\"next\"" }),
        );
        assert_eq!(style(&g), Some(PageStyle::LinkHeader));
        assert_eq!(g.confidence, Confidence::High);
        // A next URL in the body.
        let g = from_response(
            &a,
            &json!({ "data": [1], "links": { "next": "https://x/a?page=2" } }),
            &json!({}),
        );
        let p = g.pagination.unwrap();
        assert_eq!(
            (p.style, p.next.as_deref(), p.items.as_deref()),
            (PageStyle::NextUrl, Some("links.next"), Some("data"))
        );
        // Neither: the spec's page parameters, with the list from the body.
        let g = from_response(&a, &json!({ "results": [1], "count": 9 }), &json!({}));
        let p = g.pagination.unwrap();
        assert_eq!(
            (p.style, p.items.as_deref()),
            (PageStyle::Page, Some("results"))
        );
        assert_eq!(g.confidence, Confidence::Medium);
    }

    fn operation(variables: &[&str], output: Json) -> Action {
        let mut a = action(&[], output);
        a.method = "POST".into();
        a.path = String::new();
        a.parameters = Vec::new();
        a.input_schema = json!({ "type": "object", "properties":
            variables.iter().map(|v| ((*v).to_owned(), json!({}))).collect::<Map<_, _>>() });
        a.graphql = Some(crate::graphql::Call {
            kind: crate::graphql::OperationKind::Query,
            query: "query { issues { nodes { id } pageInfo { endCursor hasNextPage } } }".into(),
            operation_name: None,
        });
        a
    }

    #[test]
    fn graphql_operations_page_by_relay_variables() {
        // One real response: pageInfo under data, the cursor in `after`.
        let a = operation(&["first", "after"], json!({ "type": "object" }));
        let body = json!({ "data": { "repository": { "issues": {
            "nodes": [{ "id": 1 }],
            "pageInfo": { "endCursor": "c1", "hasNextPage": true } } } } });
        let g = from_response(&a, &body, &json!({}));
        assert_eq!(g.confidence, Confidence::High);
        let p = g.pagination.unwrap();
        assert_eq!(
            (
                p.style,
                p.page_info.as_deref(),
                p.items.as_deref(),
                p.param.as_deref(),
                p.body_field.as_deref()
            ),
            (
                PageStyle::Relay,
                Some("data.repository.issues.pageInfo"),
                Some("data.repository.issues.nodes"),
                None,
                None
            )
        );
        assert_eq!(p.check(), Ok(()));

        // Another cursor variable: sent in the body's variables, never the URL.
        let cursor = operation(&["cursor"], json!({}));
        let p = from_response(&cursor, &body, &json!({}))
            .pagination
            .unwrap();
        assert_eq!(
            (p.param.as_deref(), p.body_field.as_deref()),
            (None, Some("variables.cursor"))
        );
        // No cursor variable: a guess, with what to add.
        let none = from_response(&operation(&[], json!({})), &body, &json!({}));
        assert_eq!(none.confidence, Confidence::Medium);

        // No pageInfo, or no data at all.
        let flat = from_response(&a, &json!({ "data": { "me": { "id": 1 } } }), &json!({}));
        assert_eq!(flat.pagination, None);
        let failed = from_response(&a, &json!({ "errors": [] }), &json!({}));
        assert_eq!(failed.pagination, None);
    }

    #[test]
    fn graphql_operations_page_from_their_document() {
        let output = json!({ "type": "object", "properties": { "data": { "type": "object",
            "properties": { "issues": { "type": "object", "properties": {
                "edges": { "type": "array" },
                "pageInfo": { "type": "object", "properties": {
                    "endCursor": { "type": "string" }, "hasNextPage": { "type": "boolean" } } } } } } } } });
        let p = from_spec(&operation(&["after"], output), false)
            .pagination
            .unwrap();
        assert_eq!(
            (p.page_info.as_deref(), p.items.as_deref()),
            (Some("data.issues.pageInfo"), Some("data.issues.edges"))
        );
        // A paginate set in the document wins.
        let mut set = operation(&["after"], json!({}));
        let mut given = Pagination::new(PageStyle::Relay);
        given.page_info = Some("data.x.pageInfo".into());
        set.pagination = Some(given.clone());
        assert_eq!(from_spec(&set, false).pagination, Some(given));
        assert_eq!(
            from_spec(&operation(&[], json!({})), false).pagination,
            None
        );
    }
}

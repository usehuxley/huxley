//! How a list API pages through its results (ADR-128): an integration
//! action's `pagination` (in its overlay), and the `paginate` block of
//! `http.request` and `graphql.request` steps.
//!
//! One flat shape for every style: `style` says which fields apply, and
//! [`Pagination::check`] refuses the ones that don't. Paths are
//! dot-separated paths in the response body (a key that itself has dots,
//! such as `@odata.nextLink`, is tried whole first).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// How the next page is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageStyle {
    /// The body gives the next page's URL (`next`), e.g. `@odata.nextLink`.
    NextUrl,
    /// The body gives a cursor (`cursor`), sent back as the query parameter
    /// `param` or at `body_field` in a JSON body.
    Cursor,
    /// A `Link: <…>; rel="next"` header.
    LinkHeader,
    /// The query parameter `param` counts items to skip; pages hold
    /// `page_size` items (sent as `limit_param` if given).
    Offset,
    /// The query parameter `param` is the page number, from `start`
    /// (default 1); `page_size` is sent as `size_param` if both are given.
    Page,
    /// GraphQL connections: `page_info` is the path to a `pageInfo` with
    /// `endCursor` and `hasNextPage`; the cursor goes in `body_field`
    /// (default `variables.after`) or the query parameter `param`.
    Relay,
}

/// How a list pages through its results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Pagination {
    pub style: PageStyle,
    /// Where each page's list is (default: the body itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<String>,
    /// `next_url`: the path to the next page's URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// `cursor`: the path to the next page's cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// The query parameter that carries the cursor (`cursor`, `relay`), the
    /// offset (`offset`) or the page number (`page`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// `cursor`, `relay`: send the cursor in the JSON request body at this
    /// dotted path instead of a query parameter, e.g. `variables.after`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_field: Option<String>,
    /// `offset`, `page`: items a page holds (1–1000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u32>,
    /// `offset`: the query parameter that carries `page_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_param: Option<String>,
    /// `page`: the query parameter that carries `page_size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_param: Option<String>,
    /// `page`: the first page's number (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<u64>,
    /// `offset`: the path to how many items there are in all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<String>,
    /// `page`: the path to how many pages there are in all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_pages: Option<String>,
    /// `relay`: the path to the `pageInfo` object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_info: Option<String>,
    /// Any style: go on only while the value here is true (e.g. `has_more`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_more: Option<String>,
    /// Any style: stop once the value here is true (e.g. `last_page`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_when: Option<String>,
    /// Any style: headers sent with every page's request, e.g.
    /// `pagination-type: forward-only` for `ConnectWise` PSA.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

/// Largest `page_size`.
pub const MAX_PAGE_SIZE: u32 = 1000;

impl Pagination {
    /// A style with nothing else set.
    pub const fn new(style: PageStyle) -> Self {
        Self {
            style,
            items: None,
            next: None,
            cursor: None,
            param: None,
            body_field: None,
            page_size: None,
            limit_param: None,
            size_param: None,
            start: None,
            total: None,
            total_pages: None,
            page_info: None,
            has_more: None,
            stop_when: None,
            headers: BTreeMap::new(),
        }
    }

    /// Where each page's list is.
    pub fn items(&self) -> Option<&str> {
        self.items.as_deref().filter(|p| !p.trim().is_empty())
    }

    /// Whether the fields fit the style: the ones it needs are set and the
    /// ones it doesn't use aren't. The error names the field.
    pub fn check(&self) -> Result<(), (&'static str, &'static str)> {
        use PageStyle::{Cursor, NextUrl, Offset, Page, Relay};
        let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        let style = self.style;
        let only = |field: &'static str, present: bool, styles: &[PageStyle]| {
            if present && !styles.contains(&style) {
                Err((field, "doesn't apply to this style"))
            } else {
                Ok(())
            }
        };
        only("next", self.next.is_some(), &[NextUrl])?;
        only("cursor", self.cursor.is_some(), &[Cursor])?;
        only(
            "param",
            self.param.is_some(),
            &[Cursor, Offset, Page, Relay],
        )?;
        only("body_field", self.body_field.is_some(), &[Cursor, Relay])?;
        only("page_size", self.page_size.is_some(), &[Offset, Page])?;
        only("limit_param", self.limit_param.is_some(), &[Offset])?;
        only("size_param", self.size_param.is_some(), &[Page])?;
        only("start", self.start.is_some(), &[Page])?;
        only("total", self.total.is_some(), &[Offset])?;
        only("total_pages", self.total_pages.is_some(), &[Page])?;
        only("page_info", self.page_info.is_some(), &[Relay])?;
        if self
            .page_size
            .is_some_and(|n| !(1..=MAX_PAGE_SIZE).contains(&n))
        {
            return Err(("page_size", "from 1 to 1000"));
        }
        if self.param.is_some() && self.body_field.is_some() {
            return Err(("body_field", "set param or body_field, not both"));
        }
        if self.headers.keys().any(|k| k.trim().is_empty()) {
            return Err(("headers", "a header needs a name"));
        }
        match style {
            NextUrl if !set(&self.next) => Err(("next", "the path to the next page's URL")),
            Cursor if !set(&self.cursor) => Err(("cursor", "the path to the next cursor")),
            Cursor if !set(&self.param) && !set(&self.body_field) => Err((
                "param",
                "a query parameter (param) or body_field for the cursor",
            )),
            Offset if !set(&self.param) => Err(("param", "the query parameter for the offset")),
            Offset if self.page_size.is_none() => Err(("page_size", "items a page holds")),
            Page if !set(&self.param) => Err(("param", "the query parameter for the page number")),
            Page if self.size_param.is_some() && self.page_size.is_none() => {
                Err(("page_size", "needed with size_param"))
            }
            Relay if !set(&self.page_info) => Err(("page_info", "the path to pageInfo")),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(value: serde_json::Value) -> Pagination {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn earlier_overlays_still_read() {
        let p = parse(json!({ "style": "next_url", "next": "@odata.nextLink", "items": "value" }));
        assert_eq!(p.check(), Ok(()));
        let p = parse(
            json!({ "style": "offset", "param": "offset", "page_size": 100, "limit_param": "limit" }),
        );
        assert_eq!(p.check(), Ok(()));
        let p = parse(json!({ "style": "cursor", "cursor": "meta.next", "param": "cursor" }));
        assert_eq!(p.check(), Ok(()));
        assert!(
            serde_json::from_value::<Pagination>(json!({ "style": "link_header", "nope": 1 }))
                .is_err()
        );
    }

    #[test]
    fn fields_must_fit_the_style() {
        let p = parse(json!({ "style": "link_header", "next": "x" }));
        assert_eq!(p.check(), Err(("next", "doesn't apply to this style")));
        let p = parse(json!({ "style": "cursor", "cursor": "c" }));
        assert_eq!(p.check().unwrap_err().0, "param");
        let p = parse(json!({ "style": "cursor", "cursor": "c", "body_field": "variables.after" }));
        assert_eq!(p.check(), Ok(()));
        let p = parse(json!({ "style": "page", "param": "page", "size_param": "pageSize" }));
        assert_eq!(p.check().unwrap_err().0, "page_size");
        let p = parse(json!({ "style": "offset", "param": "skip", "page_size": 5000 }));
        assert_eq!(p.check().unwrap_err().0, "page_size");
        let p = parse(json!({ "style": "relay", "page_info": "data.issues.pageInfo" }));
        assert_eq!(p.check(), Ok(()));
        let p = parse(json!({ "style": "page", "param": "page", "has_more": "more" }));
        assert_eq!(p.check(), Ok(()));
    }
}

# ADR-128: Easier pagination for integrations and HTTP steps

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

An integration's overlay could say how a list action pages (`next_url`, `cursor`, `link_header`, `offset`), and `integration.action` with `all_pages` followed the pages into one `{items, pages, truncated}` (#75). That left gaps (sc-68):

- Pagination was set only by editing overlay JSON, with no help from the spec.
- Common styles were missing: page numbers, a cursor sent in a POST body, GraphQL `pageInfo`, and a `has_more` flag.
- `http.request` and `graphql.request` couldn't page at all.
- Every page was held in memory and in the step's output, so `max_pages` stopped at 100.

`ConnectWise` PSA pages by `page`/`pageSize` with a `Link` header, or forward-only by `pageId` (sent with `pagination-type: forward-only`). `ImmyBot` pages by `skip`/`take` and gives a `count`. Its pack paged by hand, with a `foreach` over `range(200)`.

## Decision

**One pagination shape.** `huxley_hwf::Pagination` is shared by overlays and steps. It's a flat object: a `style` field, plus the fields that style uses. `check()` refuses a field the style doesn't use, and a missing one it needs. Overlays saved before this still read.

| Style | Fields | Next page |
|---|---|---|
| `next_url` | `next` | The URL at `next` in the body |
| `link_header` | | `Link: <…>; rel="next"` |
| `cursor` | `cursor`, then `param` or `body_field` | The cursor goes in a query parameter, or at a dotted path in the JSON body |
| `offset` | `param`, `page_size`, `limit_param`, `total` | Offset plus `page_size`. Stops at a short page or at `total` |
| `page` | `param`, `start`, `page_size`, `size_param`, `total_pages` | Page number plus one. Stops at an empty page, a short page (with `page_size`), or `total_pages` |
| `relay` | `page_info`, then `param` or `body_field` (default `variables.after`) | `endCursor`, while `hasNextPage` |

Every style also takes these fields:

- `items`: where each page's list is.
- `has_more`: go on only while this is true.
- `stop_when`: stop once this is true.
- `headers`: sent with every request, e.g. ConnectWise's `pagination-type: forward-only`.

A cursor or URL that comes back unchanged ends the paging, so a buggy API can't loop forever. Next-page URLs must stay on the first request's origin: the connection's server, or for `http.request` the first URL's.

**`paginate` on `http.request` and `graphql.request`.** It's a step field beside `with`, with the same styles and `max_pages` (default 20, at most 100). The output is `{items, pages, truncated}`, as `all_pages` gives. GraphQL paths start at the response body (`data.…`). A page with `errors` fails the step.

**`each_page`, one page at a time.** `integration.action`, `http.request` and `graphql.request` take an `each_page` block. Its steps run once per page, with `page` (`items`, `number`, `count`) in scope. The step's output is `{pages, items_seen, truncated}`. `max_pages` defaults to 1000 and may be up to 10,000, the same as `foreach`'s item limit. The run's timeout still applies.

The step becomes a container in the walk (ADR-021):

- Its journal record holds the evaluated request.
- Each page fetch is a journal record of its own, `<id>#page[<n>]`: a step job, retried by the step's `retry`, with a rate-limit wait like any action call. Its input carries where the page is (the `next` from the page before: a URL, a query parameter or a body field). Its output is the page's items, their count, and where the next page is.
- The next page is scheduled only once the current page's steps are done. Its items are then dropped from the journal, and only `count` and `next` are kept.

So only one page's items are ever kept. A worker restart picks up from the journal. Resuming a failed run fetches only the page that failed, and later ones.

**Detecting a style.** `huxley_integrations::detect` makes a guess, with a confidence and reasons in plain words:

- **From the spec:** parameter names (`cursor`, `page`/`pageSize`, `offset`/`limit`, `skip`/`take`, `$skip`/`$top`, `pageId`) and response fields (`@odata.nextLink`, `nextLink`, `next`, `next_cursor`, `has_more`, `pageInfo`, totals).
- **From one real response (Try It):** its body and `Link` header, with the spec filling in what a response can't show, such as which parameter takes the cursor. Try It calls only GET actions, through a connection the person can manage.

The API is `POST /integrations/{id}/actions/{key}/detect-pagination`.

- **At import, only a High guess is applied** to the action: a next-page URL, a declared `Link` header, `pageInfo`, or a cursor field with a matching parameter. These are unambiguous. A Medium guess (paging-like parameter names) is never applied unasked, because those names sometimes mean something else. The overlay's pagination always wins over the spec's.
- **In the action's Edit form on the integration page,** the Pagination section shows the current pagination: yours, or the spec's. **Detect** and **Try It** fill the fields with a guess and its reasons. Nothing is saved until **Save**. Saving pagination equal to the spec's leaves the overlay empty, so a newer spec's guess can still apply.

## Consequences

- No migration. Pagination lives in overlay JSON and in workflow documents. `step_runs` already takes any step key.
- The HWF schema gains `paginate`, `max_pages` and `each_page` on the two request steps, and `each_page` on `integration.action`. All are optional, so older documents are unchanged. A request step with `each_page` shows an **Each page** lane on the canvas that loops back on **Next page**.
- An overlay can't yet say "this action doesn't page" over a High guess from the spec. Nothing uses pagination unless a step asks for `all_pages` or `each_page`, so this is unlikely to matter. A `none` style can come later.
- The ImmyBot pack can drop its hand-written loop for `each_page` with `{ style: offset, param: skip, limit_param: take, page_size: 500, total: count, items: results }`. That's left to a pack release.

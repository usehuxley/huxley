# API

Everything the Huxley apps do goes through Huxley's HTTP API, so anything you can do in the app, you can script. This page shows you how to get access, make your first call, and the rules every endpoint follows. The [API reference](https://docs.usehuxley.io/api/reference/) lists every endpoint in detail.

**Who this is for:** developers writing scripts and integrations against Huxley.

**Before you start:** you need an API token (below). What a token can do is limited by the roles of the person or service account it belongs to.

::: warning Huxley is pre-release, and so is its API
Until 1.0, endpoints, fields and error types can change or go away between releases, without a deprecation period. Pin the Huxley version your scripts and integrations were written against, and check the reference again when you upgrade. A stability policy comes with 1.0.
:::

## The reference and the OpenAPI document

- **[Browse the API reference](https://docs.usehuxley.io/api/reference/)**: every endpoint, its parameters, request and response bodies, the errors it returns, whether it needs signing in, and sample calls (curl, JavaScript, Python and more) for your server.
- **[Download the OpenAPI document](https://docs.usehuxley.io/api/v1/openapi.json)** (OpenAPI 3.1, JSON): for Postman, Insomnia, code generators, or importing into another tool.

Both describe the current development version (the `main` branch). Your own server serves the document for the version it runs, at `https://<your-huxley>/api/v1/openapi.json`, and `huxley openapi --out openapi.json` writes it to a file. When the two differ, trust your server's.

## Get a token

Choose who the token acts as:

- **Yourself**, for your own scripts and tools: create a **personal API token** on your profile, under **API Tokens**. It must expire within a year.
- **An integration**, such as an RMM sync: ask an administrator to create a **service account** under **Settings → Service Accounts**, give it roles, and create a token for it. Service account tokens can be set never to expire.

Either way, choose what the token **Can use**: **All permissions** (everything its owner's roles allow) or **Only selected permissions**. A token never gets more than its owner has. The token (`hxp_…`) is shown only once. See [API access](accounts.md#api-access) for the steps.

::: tip Least privilege
Give a token only the permissions its script needs, and the shortest expiry that works. The permission ids are listed in the [permission reference](accounts.md#permission-reference).
:::

## Make your first call

Send the token in the `Authorization` header:

```sh
export HUXLEY_TOKEN=hxp_...
curl -H "Authorization: Bearer $HUXLEY_TOKEN" https://huxley.example.com/api/v1/auth/me
```

`/api/v1/auth/me` answers with who the token acts as, the permissions they hold and the modules that are on, so it's a good first check. A `401` means the token is wrong, expired or revoked; a `403` means it's valid but not allowed to do that.

## Conventions

These apply to every endpoint under `/api/v1`.

- **Address:** `https://<your-huxley>/api/v1/…`. JSON request and response bodies, in UTF-8, with `camelCase` field names.
- **Identifiers** are UUIDs. **Times** are RFC 3339, in UTC.
- **Scope:** results only include what the token's owner, and the token's permissions, may see.
- **From a browser:** the API doesn't allow cross-origin requests, so call it from a server, a script or a tool, not from another website's JavaScript.
- **Limits:** request bodies up to 2 MiB (uploads up to the server's upload limit), and 30 seconds per request.
- **Request ids:** every response carries an `x-request-id` header. You can send your own. Include it when you report a problem, as it ties your call to the server's logs.

### Lists and paging

Lists are paged with cursors, and answer `{ "items": [...], "nextCursor": "..." }`.

- Pass `limit` for the page size: 50 by default, at most 200.
- To get the next page, pass the `nextCursor` you got as `cursor`. Stop when `nextCursor` is `null`.
- Treat cursors as opaque: don't build or change them. An invalid cursor answers `400`.

```sh
curl -H "Authorization: Bearer $HUXLEY_TOKEN" \
  "https://huxley.example.com/api/v1/users?limit=100&cursor=$NEXT"
```

### Errors

Errors are RFC 9457 problem details, with `Content-Type: application/problem+json`:

```json
{
  "type": "https://usehuxley.io/problems/validation",
  "title": "Validation failed",
  "status": 422,
  "detail": "Two fields are invalid.",
  "errors": [{ "pointer": "/name", "message": "Must not be empty." }]
}
```

- Branch on `type` (or `status`), not on the wording of `title` or `detail`. Show `detail` to people.
- Validation errors list each field's problem in `errors`, with a JSON Pointer into your request.
- A record you may not see answers `404`, the same as one that doesn't exist, so the API doesn't reveal what's in other organizations.

| Status | `type` ends in | Means |
|---|---|---|
| 400 | `bad-request` | The request is malformed, or a cursor or header is invalid |
| 401 | `unauthorized` | No token, or it's invalid, expired or revoked |
| 403 | `forbidden` | The token is valid but may not do this |
| 404 | `not-found` | It doesn't exist, or you may not see it |
| 409 | `conflict` | Someone changed it since you read it, a duplicate, or a change its state doesn't allow |
| 422 | `validation` | Well-formed but invalid input; see `errors` |
| 429 | `rate-limited` | Too many requests, for example sign-in attempts; wait and try again |
| 500 | `internal` | Something went wrong on the server; the details are in its logs |
| 503 | `unavailable` | Something Huxley depends on is down |

## Other ways in

Some parts of Huxley have their own entry points, documented on their pages:

- **The client portal's API** (`/api/portal/v1`) uses a portal contact's session instead of a token. It's what the [client portal](portal.md) uses.
- **SCIM** (`/scim/v2`) is for identity providers, with a per-provider token. See [Provisioning (SCIM)](scim.md).
- **Webhooks** start workflows from other systems. See [Triggers](workflows.md#triggers).
- **The MCP server** lets AI clients use Huxley as you, signing in with OAuth. See [MCP server](mcp.md).

The few endpoints that need no sign-in (signing in itself, emailed links, public forms, health checks) are marked in the reference.

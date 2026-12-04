# API reference

> [!WARNING]
> **Huxley is pre-release, and so is its API.** Until 1.0, endpoints, fields and error types can change or go away between releases, without a deprecation period. Pin the Huxley version your scripts and integrations were written against, and check this reference again when you upgrade. A stability policy comes with 1.0.

Everything the Huxley apps do goes through this API, so anything you can do in the app, you can script.

- **[Browse the API reference](https://docs.usehuxley.io/api/reference/)**: every endpoint, its parameters, request and response bodies, and the errors it returns.
- **[Download the OpenAPI document](https://docs.usehuxley.io/api/v1/openapi.json)** (OpenAPI 3.1, JSON): for Postman, Insomnia, code generators, or importing into another tool.

Both describe the current development version (the `main` branch). Your own server also serves the document for the version it runs, at `https://<your-huxley>/api/v1/openapi.json`, and `huxley openapi --out openapi.json` writes it to a file. When the two differ, trust your server's.

## Calling the API

- **Address:** `https://<your-huxley>/api/v1/…`, with JSON request and response bodies and `camelCase` field names. Identifiers are UUIDs, and times are RFC 3339 in UTC.
- **Signing in:** create a personal access token on your profile, or a service account under **Settings → Service accounts** for an integration, and send it as `Authorization: Bearer hxp_…`. A token can do only what its scopes and its owner's roles allow. See [API access](accounts.md#api-access).
- **Lists** are paged with cursors: pass `limit` (up to 200) and the `nextCursor` from the previous page as `cursor`, until `nextCursor` is `null`.
- **Errors** are RFC 9457 problem details (`application/problem+json`): branch on `type` and `status`, and show `detail` to people. Validation errors list each field's problem in `errors`, with a JSON Pointer into your request.
- **Every response** carries an `x-request-id`. Include it when you report a problem.

```sh
curl -H "Authorization: Bearer $HUXLEY_TOKEN" https://huxley.example.com/api/v1/auth/me
```

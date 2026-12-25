# ADR-142: Storage buckets and blobs: storage integrations and `storage.*` steps

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

The product owner asked (sc-304) for workflows to act on **S3 and S3-compatible buckets** (Amazon S3, MinIO, Wasabi, Cloudflare R2, Backblaze B2, DigitalOcean Spaces, …) and **Azure Storage blobs**: list what's there, read and write objects, delete and copy them, and hand out time-limited links. Typical uses: drop a report or an export into a client's bucket, pick up a CSV a vendor uploads, check that last night's backup file exists and isn't empty, share a file with a client for a day.

A workflow could already reach these APIs with `http.request`, but it would have to sign every request itself (AWS Signature Version 4, Azure Shared Key), which expressions can't do safely, and the keys would sit in secrets rather than in a connection.

ADR-137 (MCP servers) and ADR-140 (AI providers) set the pattern for an API that isn't an OpenAPI spec: a small **document** with its own `source_format`, imported into a `Definition` with no actions, so connections, sealing, sharing down the tree, versions, packs, Git sync and the Integrations page come unchanged.

Huxley's own object storage (`[storage]`, `huxley-storage`, the `object_store` crate) is a different thing: where Huxley keeps attachments and spilled payloads, configured by the operator. It isn't reused for workflow buckets: `object_store` makes its own HTTP connections, so the engine's egress policy (public addresses only, checked redirects, size limits) wouldn't apply, and its errors can carry request URLs (with SAS tokens in them).

## Decision

### A storage account is an integration (`source_format: storage`)

A bucket store is registered as an **integration** whose source document is a storage document:

```yaml
storage:
  provider: s3                 # s3 or azure_blob
  title: Client Backups (Wasabi)
  description: Nightly exports
  url: https://s3.eu-central-1.wasabisys.com   # S3: the endpoint (default: AWS for the region)
  region: eu-central-1         # S3: the region requests are signed for
  path_style: true             # S3: bucket in the path, not the host name
  bucket: acme-backups         # optional: the bucket steps use when they don't say
```

```yaml
storage:
  provider: azure_blob
  account: contosoreports      # the storage account (default URL https://<account>.blob.core.windows.net)
  url: http://127.0.0.1:10000/devstoreaccount1   # optional: Azurite, sovereign clouds, private endpoints
  bucket: reports              # optional default container
```

It becomes a `Definition` with `source_format: storage`, the endpoint as its one server, auth schemes for its provider (below), **no actions**, and `Definition::storage` (the provider, region, path style, account, default bucket).

- **S3 endpoint.** Without `url`, `region` is required and the URL is `https://s3.<region>.amazonaws.com`. With a `url`, `region` defaults to `us-east-1` (what MinIO expects; R2 takes `auto`). `path_style` defaults to off for AWS and on for a custom endpoint, since every common S3-compatible service accepts path-style requests and MinIO needs them.
- **Azure endpoint.** `account` is required unless the URL's host names it (`<account>.blob.core.windows.net`, also the US Government and China clouds). A URL whose path starts with the account (Azurite) works as is.
- A connection's own base URL still overrides the integration's, as for every connection (one integration per provider, a different endpoint per client).

**Add Storage** on the Integrations page asks for the provider, a name, the endpoint fields above, and optionally the first connection's credentials; it writes the document and creates the integration (`POST /api/v1/integrations/storage`, `integration:manage`; with credentials, also its first connection, shared with the organizations below by default, `connection:manage`). Files and packs carry the document like any spec; credentials never travel.

### Credentials are connections

| Provider | Auth scheme | Connection fields | How requests are signed |
|---|---|---|---|
| S3 | `keys` (HTTP basic) | **Access Key ID** (`username`), **Secret Access Key** (`password`, secret) | AWS Signature Version 4 (`aws-sigv4`, Apache-2.0, already used for Bedrock), service `s3`, the document's region |
| Azure | `shared_key` (API key) | **Account Key** (`key`, secret) | Shared Key (HMAC-SHA256 of the canonical request) |
| Azure | `sas` (bearer) | **SAS Token** (`token`, secret): the query string, `sv=…&sig=…` | appended to every request URL |
| Azure | `entra` (OAuth 2.0 client credentials) | **Client ID**, **Client Secret**; the **tenant** as a server variable | a bearer token for `https://storage.azure.com/.default` from `login.microsoftonline.com/<tenant>`, cached and refreshed like every client-credentials connection |

As for Bedrock, the S3 secret is never sent: each request is signed. Session tokens, instance roles and managed identities aren't offered (a stored temporary credential would expire; the instance's own identity would let any workflow author use it). Connections are sealed with the organization's data key and shared down the tree like any other; a step uses the nearest connection the run's organization may use unless it names one.

### The steps

Seven step types, one per operation, so the editor's catalog and the JSON Schema show each one's fields:

```yaml
- id: upload
  type: storage.put
  storage: client-backups     # the integration's key (fixed)
  connection: acme            # optional, fixed: a connection key or a pack's alias
  with:
    bucket: acme-backups      # optional when the integration has a default
    key: "exports/{{ run.id }}.csv"
    text: "{{ steps.export.output.csv }}"
    content_type: text/csv
```

| Type | `with` | Output |
|---|---|---|
| `storage.list` | `bucket`, `prefix`, `delimiter` (e.g. `/`, for folders), `limit` (default 1000, at most 10000), `cursor` | `{ bucket, objects: [{key, size, modified, etag}], prefixes, cursor, truncated }`; pass `cursor` back for the next page |
| `storage.get` | `bucket`, `key`, `as` (`auto` default, `text`, `base64`, `json`), `max_bytes` | `{ key, size, content_type, etag, modified, metadata, encoding, content }` |
| `storage.put` | `bucket`, `key`, one of `text`, `base64`, `json` or `from_url` (with `headers` for the download); `content_type`, `metadata`, `overwrite` (default true) | `{ bucket, key, size, etag }`, and `parts` with `from_url` |
| `storage.head` | `bucket`, `key` | `{ exists, key, size, content_type, etag, modified, metadata }`; a missing object is `exists: false`, not a failure |
| `storage.delete` | `bucket`, `key` | `{ key, deleted }` (`deleted: false` when it wasn't there) |
| `storage.copy` | `bucket`, `key`, `to_bucket` (default: the same), `to_key` | `{ bucket, key, etag, status }` (Azure copies can be `pending` for large blobs) |
| `storage.presign` | `bucket`, `key`, `method` (`get` or `put`), `expires` (default `1h`, at most `7d`), `content_type` (for `put`) | `{ url, method, headers, expires_at }`: the headers whoever uses the URL must send (Azure's `x-ms-blob-type` for a put, the signed content type) |

- `storage` and `connection` are fixed (not expressions), so publishing checks the integration exists and is a storage integration, and pack installs can bind the connection (sc-196). Everything in `with` may be an expression.
- **Content.** `get` with `as: auto` returns UTF-8 as text and anything else as base64 (`encoding` says which); `json` parses it. `put` takes text, base64 (decoded before upload) or a JSON value (sent as JSON, `application/json` by default). The engine has no run files, so these are the ways in and out; values over the payload spill threshold go to object storage like any large step input or output.
- **Size limits.** `get` reads at most `max_bytes` (default 5 MiB, at most 25 MiB): a larger object fails with `kind: limit` before its body is read when the size is known, or as soon as the limit is passed. `put` takes at most 25 MiB of `text`, `base64` or `json`. Bigger files come from a URL (below).
- **Lists** ask the service for one page of at most `limit` (S3 caps a page at 1000 and Azure at 5000; Huxley follows continuation pages until `limit`), and return the service's continuation token as `cursor` when there's more.
- **Copy** stays within one connection (S3 `CopyObject`, Azure `Copy Blob` within the account); copying between accounts is a `get` then a `put`.
- **Large uploads (sc-306).** `put` with `from_url` downloads an http(s) URL (through the egress client and policy, like `http.request`; `headers` for the download) and streams it into the object without holding it in memory:
  - In parts of 8 MiB, or larger if the cap needs more than 10,000 parts. A download that fits in one part is a single upload.
  - **S3:** `CreateMultipartUpload`, `UploadPart`, then `CompleteMultipartUpload`. On any failure (the download, a part, the cap, the completion) it's `AbortMultipartUpload`, so no parts are left behind to be billed.
  - **Azure:** `Put Block` for each part, then `Put Block List`. The content type and metadata go on the block list. Blocks never committed are discarded by the service, so there's nothing to abort.
  - The whole object is capped at `[engine.egress] max_transfer_bytes` (`HUXLEY_ENGINE__EGRESS__MAX_TRANSFER_BYTES`, default 5 GiB). A download whose length is known to be over the cap is refused before anything is uploaded; one without a length fails with `kind: limit` once it passes the cap, and the upload is given up.
  - `content_type` defaults to the download's own. `overwrite: false` is checked when the parts are committed.
  - Copying between storages is a `presign` (get) on one and a `put` with `from_url` on the other.
- **Presigned URLs.** S3: SigV4 query signing. Azure:
  - **Shared Key connections:** a service SAS signed with the account key (`sp=r` for get, `sp=cw` for put, HTTPS only unless the endpoint is `http`).
  - **Entra ID connections (sc-306):** a user delegation SAS. The step asks for a user delegation key (`Get User Delegation Key`) valid from a minute ago until the URL expires, and signs with it. The app needs the **Storage Blob Delegator** role on the account (or a role that includes it), plus a data role that allows the read or write. A refused key request fails with `kind: denied` and says which role is needed. Azure caps user delegation keys at 7 days, the same as `expires`.
  - **SAS connections:** still `kind: unsupported` (the SAS token is already the URL's credential). A presigned URL is a credential until it expires: it's kept in the run's history like any output, so keep `expires` short.

### Requests, errors and secrets

- All traffic goes through the engine's **egress client and policy** (`[engine.egress]`), as `http.request`: public addresses only unless allowed (a MinIO or Azurite on the local network needs `allow_private` or `private_hosts`), link-local never, redirects checked. Steps don't follow redirects to other hosts with credentials: S3 and Azure don't redirect signed requests in normal use.
- Keys and bucket names are percent-encoded per path segment (`/` kept), so `reports/2026 Q4.pdf` works.
- **Failures** carry a `kind` that `try`/`catch` can match, and the `status` that `retry.on` matches (`5xx`, `429`):

| Kind | When |
|---|---|
| `not_found` | The bucket, container or object doesn't exist (404). `code` is the service's (`NoSuchKey`, `BlobNotFound`, …). |
| `exists` | `put` with `overwrite: false`, or a copy, and the object is already there (412/409). |
| `denied` | The credentials were refused (401/403): `code` (`AccessDenied`, `AuthenticationFailed`, `SignatureDoesNotMatch`). |
| `storage` | Any other error answer: `status`, `code`, `message` (the service's XML error, clipped). |
| `limit` | Larger than `max_bytes` (or the put limit). |
| `connection`, `auth`, `definition` | As for `mcp.call`: no usable connection, a connection that can't get a token, a key that isn't a storage integration. |
| `egress`, `network`, `timeout` | As for `http.request`. |
| `unsupported` | An operation the connection's auth can't do (presign with a SAS token connection). |

- **No secrets in runs.** Errors are built from the status and the service's error code and message, never from request URLs or headers (an Azure SAS token is in the URL). Signatures and tokens never appear in inputs or outputs except a presigned URL the step was asked for.
- The connection's "last used" is updated on each call, as for actions and MCP servers.

### Editor, permissions, tests

- The workflow editor's catalog has the seven steps under **Actions**, with a storage-integration picker, a connection picker and each operation's fields. `GET /api/v1/integrations/storage/available?orgId=` lists the storage integrations an organization's workflows can use (the nearest with each key) with their usable connections; it needs `workflow:read` there.
- **Bucket picker (sc-306).** **List Buckets** (or **List Containers**) under the connection asks the service through `GET /api/v1/integrations/storage/buckets?orgId=&storage=&connection=`. That's S3 `ListBuckets` or Azure `List Containers`, one page, sorted, at most 1000. Choosing one sets `with.bucket`, and the field stays free text for expressions. The call uses the connection's credentials, so it needs `workflow:write` at the organization. A connection that can't list (a SAS for one container, or keys scoped to one bucket) gets a 422 with the service's reason, and the editor says to type the name instead.
- No new permissions: storage integrations are `integration:manage`, their connections `connection:manage`, workflows that use them are published like any other.
- `storage.put`, `storage.delete`, `storage.copy` and `storage.presign` act on what they're given: under the `trust_ai` rules (ADR-095) they need an approval (or `trust_ai`) when their input comes from `ai.prompt` or `ai.extract`, like any acting step. `storage.list`, `storage.get` and `storage.head` only read.
- Test runs mock storage steps like any step (`mocks: { upload: {...} }`).

## Consequences

- Workflows reach S3, S3-compatible and Azure Blob storage with credentials kept, shared and bound like every other connection, inside the egress policy.
- `Definition` gains `storage` (like `ai`); code that walks actions sees none for storage integrations.
- Values a step holds are in memory and capped at 25 MiB. `from_url` streams larger objects in parts, holding at most two parts at a time.
- **Google Cloud Storage (sc-306)** works through `provider: s3`: set `url: https://storage.googleapis.com`, `region: auto` and `path_style: true`, and use an HMAC key (Cloud Storage → Settings → Interoperability) as the access key and secret. Lists, get, put, head, delete, copy, presign and multipart uploads use the XML API's S3 compatibility. `real_gcs` in `crates/huxley-engine/tests/storage_steps.rs` runs the round trip when `HUXLEY_TEST_GCS_KEY`, `_SECRET` and `_BUCKET` are set.
- The sc-306 amendment closed the original follow-ups: user delegation SAS, GCS, pickers and multipart uploads.

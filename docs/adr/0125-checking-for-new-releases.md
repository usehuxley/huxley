# ADR-125: Checking for new releases

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-10

## Context

Huxley is self-hosted. Nothing told an instance's owners that a new release was out, so instances could run old versions, with fixed security issues, for a long time. Some installs are air-gapped and must never call out.

## Decision

- **The scheduler checks** a minute after it starts, then every 24 hours. It GETs `updates.url`, by default `https://api.github.com/repos/usehuxley/huxley/releases/latest`, with a 15-second timeout. It reads `tag_name` (a leading `v` dropped), `html_url`, `name` and `published_at`, and ignores drafts and prereleases. A 404 means there are no releases yet and isn't an error.
- **It sends nothing about the instance.** The request carries a User-Agent of `huxley/<version>` and `Accept: application/vnd.github+json`, and nothing else: no instance ID, no counts.
- **`updates.check = false` turns it off.** Then Huxley never calls out. On by default. Compose sets it from `HUXLEY_UPDATE_CHECK`, Helm from `updates.check`.
- **Versions compare as semver** (the `semver` crate). If the running version isn't valid semver, no update is reported.
- **One `update_check` row** keeps what the last check found, or the error, and the version owners were last told about. It's a system table: row-level security allows it only in system scope, like `system_email`.
- **Owners are told once per version.** When the latest release is newer, the check sets `notified_version` with `UPDATE … WHERE notified_version IS DISTINCT FROM $1` and notifies only if that changed the row, in the same transaction. Two schedulers checking at once can't both notify. Everyone holding Owner at the root, directly or through a team, gets a `system.update_available` notification (in the app and by email by default; not mandatory) linking to Settings → Updates.
- **Settings → Updates** shows the running version, the latest release, when it last checked and the last error, with **Check now**. The API is `GET /api/v1/platform/updates` and `POST /api/v1/platform/updates/check` (409 when checks are off). They need `platform:email:manage`, the instance permission owners and administrators already hold for the instance's own email settings, rather than a new permission.
- **Huxley never updates itself.** Updating stays with whoever runs the instance.
- The code is a small crate, `huxley-updates`, used by the scheduler and the API.

## Consequences

- Owners learn about new releases without watching GitHub.
- Each instance makes one small request a day to GitHub (or the configured mirror), which reveals its address and version to that host. Air-gapped and privacy-minded installs turn it off.
- No releases exist yet, so until the first one the check finds nothing (404) and the page says so.
- A newer dedicated permission can replace `platform:email:manage` here later if roles need to separate the two.

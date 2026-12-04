# ADR-121: System email is set up in the database

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-04

## Context

Huxley's own email (sign-in and portal links, invitations, password resets, notifications, the `core.email` step) was configured only through the server's environment: `HUXLEY_EMAIL__SMTP_URL`, or `HUXLEY_EMAIL__GRAPH__*` for Microsoft 365, plus `HUXLEY_EMAIL__FROM`. Sending through Microsoft Graph needed those variables or the Microsoft Graph pack. Nothing made a new instance set email up, so it often ran without it, and password resets, invitations and portal sign-in quietly weren't offered. The SMTP password or Graph client secret sat in `.env` files, compose files, Helm values and Terraform variables. Changing any of it meant editing the deployment and restarting every process.

## Decision

- **One `system_email` row** holds the settings: SMTP (host, port, security STARTTLS, TLS or none, an optional username) or Microsoft Graph (tenant ID, client ID, optionally another cloud's Graph and sign-in URLs), and the From address. The password or client secret is sealed with huxley-crypto (AES-256-GCM under the root organization's data key, wrapped by the KEK), like integration connection secrets. It's write-only: the API and the UI only say whether one is saved.
- **The setup wizard (ADR-119) gets an Email step** after Company. It's required: setup can't be finished without saving email settings.
- **Settings → Email** changes them later, with the permission `platform:email:manage` (instance-wide). The API is `GET`/`PUT /api/v1/platform/email`.
- **The CLI does the same for automated installs:** `huxley admin email smtp`, `graph`, `show` and `test`. Passwords and secrets are read from stdin (`--password-stdin`, `--client-secret-stdin`).
- **Test messages.** The wizard and Settings can send a test email with the settings as entered, without saving them (`POST /api/v1/platform/email/test`). `huxley admin email test` sends one with the saved settings.
- **Live reload.** The process that saves new settings uses them at once. Other processes reload them within 15 seconds. No restart.
- **Admin-sent password resets.** An administrator with `user:update` can email a user a password reset link from Settings → Users (`POST /api/v1/users/{id}/password-reset`). Only owners can send one to an owner, and nobody to themselves. Their current password keeps working until the link is used.
- **The environment variables are removed.** The server's `email` configuration section is gone. If any `HUXLEY_EMAIL__*` variable is still set, the server logs a warning at startup and ignores it. The deployment templates (Compose, Helm, Terraform, the marketplace image) no longer carry email settings.

## Consequences

- Every new instance has working email before it's used, and the owner has seen a test message arrive.
- Email secrets are encrypted at rest with everything else Huxley stores, and are out of deployment files, environment listings and process inspection.
- Email can be changed without redeploying, and the change is audited.
- A test send makes the server connect to whatever host and port the administrator enters, so an instance administrator can use it to probe hosts the server can reach. That's acceptable: it's limited to holders of `platform:email:manage`, who are trusted like whoever configures the server.
- Existing instances must set email up once under Settings → Email (or with `huxley admin email`). Nothing is imported from the old environment variables.
- Installs that skip the wizard (`bootstrap --skip-setup`) set email up with the CLI or in Settings.

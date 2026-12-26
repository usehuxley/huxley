# ADR-144: Impersonating staff and client contacts

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

The product owner asked (sc-318) for administrators to **impersonate users and clients**: see Huxley as a staff member sees it, or the client portal as one of a client's contacts sees it, to answer "why can't I see that queue?" or "what does the portal show me?". Their requirements: it's gated behind specific administrative permissions, it's logged in the audit log with a **reason** the administrator must give, and a **passkey check** is forced when it starts.

Impersonation is a way to act with someone else's access, so it has to be harder to misuse than the account it's used from. The design follows from three rules:

1. It never gives the administrator more than they already have.
2. Everything done under it is attributable to the administrator.
3. It can't be used to take the account over, or to make the person's own attestations for them.

## Decision

### Permissions

Two new permissions, held by **no system role except Owner** (whose `*` covers them):

| Permission | Scope | Lets you |
| --- | --- | --- |
| `user:impersonate` | Org | Impersonate a staff member whose roles are **all** at organizations where you hold it (and below, when your grant is inherited). Someone with no roles needs it at the root. |
| `portal:impersonate` | Org | Open the portal as an active portal account of a company where you hold it (the portal module must be on there). |

A staff member can be impersonated only when all of these hold:

- they aren't you, aren't a service account, and aren't disabled;
- they don't hold the **Owner** role (owners are never impersonated);
- you hold **every permission they hold, wherever they hold it** (`Principal::lacks_for`): each of their grants must be covered by one of yours with the same permission at that organization or above, and an inherited grant of theirs needs an inherited one of yours. So impersonating them gains you nothing you couldn't already do; it only shows you what they see.

These are checked when the passkey check starts, again when the impersonation starts, and **again on every request** under it. If roles change so that it's no longer allowed, the impersonation ends (`revoked`).

### Starting: a reason and a fresh passkey check

`POST /api/v1/impersonation/options` (with `userId` or `portalAccountId`) checks the rules above and starts a WebAuthn ceremony for the administrator's own passkeys (a new ceremony kind, `verify`): user verification required, five minutes to answer, used once, bound to the administrator. `POST /api/v1/impersonation` answers it with the reason (5 to 500 characters) and starts the impersonation **in the same transaction** that verifies the passkey. A password, an authenticator code, a single sign-on or an API token never stands in, and a session that's impersonating can't start another.

### A separate, short-lived session bound to the administrator's

An impersonation is a row in `impersonations`: who, whom, why, the administrator's session, and when it ends. It lasts `auth.impersonation_minutes` (default **30**, 5 to 240), and isn't extended by activity.

- **Staff:** its token is a second cookie, `hx_impersonation`, which works **only beside the administrator's own session cookie** (the row names that session). A request carrying both runs as the person; the token alone authenticates nothing. Ending it (`POST /api/v1/impersonation/end`, the banner's **End**) drops the cookie and the administrator is back in their own session. Signing out ends both. When the administrator's session ends, so does the impersonation.
- **Portal:** the response carries a one-time link to the company's portal (its portal domain, else `http.portal_public_url`), good for 2 minutes. Opening it starts a portal session tied to the impersonation: it lasts no longer, needs no second factor of the contact's, and stops working when the impersonation ends or the administrator's staff session does. **Sign Out** in the portal ends the impersonation.

Requests under an impersonation run as the person: their permissions, their organizations, their "mine". The web app and the portal show an always-visible banner: "Viewing as *name* — End".

### Audit

- `impersonation.started` (actor: the administrator; target: the person or portal account; details: the reason, when it ends, that the passkey verified), `impersonation.ended` (with why: `ended`, `signed_out`, `expired`, `revoked`), `impersonation.portal_opened`, and `impersonation.passkey_failed`.
- **Every audit record written during an impersonation names the administrator as the actor**, with `details.impersonation = { id, onBehalfOf: { type, id } }`. That's inside the hashed record (ADR-086), so it can't be changed afterwards. It's done once, in `huxley_db::audit::record`, from the request context's `impersonation`, so no handler has to remember.
- Every change request (anything but `GET`/`HEAD`/`OPTIONS`) made while impersonating a staff member is also recorded as `impersonation.request` with its method and path, whether or not its handler writes an audit record of its own.

Outside the audit log, records keep the person as their author (a ticket note's author is who it's shown as), since the request is theirs; the audit log is where the administrator is named.

### Telling the person

Staff members get a **mandatory security notice** (`security.impersonated`, in the app and by email) when someone impersonates them, as for a password change. `auth.impersonation_notify = false` turns it off. Portal contacts aren't emailed: the portal is the MSP's support channel to them, and a "someone signed in as you" email from it would alarm more than inform; the audit log (visible to the client's organization with `audit:read` there) records it.

### What's blocked while impersonating

One list (`impersonation_routes::blocked`), checked on every request before its handler:

- the person's sign-in and account security: password, passkeys, MFA, sessions, email verification, API tokens, connected apps and OAuth consent (`/auth/*`, `/oauth/*` changes);
- access administration: users, roles, role assignments, teams, service accounts, security settings;
- secrets, even to read: the credential vault, a connection's event endpoint (its URL carries the hook token) and dev git sources (their webhook tokens);
- any change whose path has a secret-like word as a segment or a `-`/`_`/`.` part of one (`secret`, `token`, `reveal`, `key`, `credential`, `password`, `passkey`, `mfa`, `totp`, `enrollment`, plurals too), wherever the route lives, so a new route that reveals or rotates a secret is blocked without being listed. Whole words only: `/keyboards` doesn't count. This can also catch an ordinary change whose key looks secret (a variable named `api_key`); that's the safe side;
- things a person attests to themselves: approvals and decisions (anything named `approv…`, `/decision`), standing approvals, their own signatures (`/sign/mine`), the Huxley Agent (whose approvals are signed with the person's own passkey) and confirming script runs;
- starting another impersonation (no nesting).

A unit test (`every_secret_route_in_the_api_is_blocked`) walks every operation in the OpenAPI document: any whose path or operation id has one of those words must be blocked, or be listed, with a reason, as a read that shows no secret value. A new secret route fails the test rather than being let through.

**The portal is read-only** while impersonating (`impersonation_routes::portal_blocked`): only `GET`/`HEAD`, and Sign Out. Every portal request also re-checks that the staff member still holds `portal:impersonate` at the company; if not, the impersonation ends (`revoked`). Almost everything a contact changes in the portal is theirs to attest to (signing, accepting quotes, paying invoices, approving, signing off the responsibility matrix), and staff can raise or answer tickets for a client from the staff app.

## Consequences

- Owners hold both permissions; anyone else needs a custom role with them. Because of the "nothing you don't hold" rule, `user:impersonate` alone is useless: an administrator can only impersonate people below them.
- Requests under a staff impersonation load both people's grants, to re-check the rules: a few more queries, only while impersonating.
- A page that writes as a side effect of a `GET` would do so as the person; there are none we know of in the portal.
- The rules, the blocked list, the time limit and the notice are each in one place, so any of them can change without touching the rest: the permissions in `huxley-authz`, the rules in `impersonation_routes::user_refusal`, the list in `impersonation_routes::blocked`, the lifetime and notice in `[auth]`.

## Alternatives considered

- **Swap the session cookie** for one of the person's. Simpler for the app, but the person's session would stand alone: stolen, it would work without the administrator's. The second cookie only works beside the session that started it.
- **Record the person as the actor** in the audit log, with the administrator in the details. That reads as if they did it. The administrator is accountable, so they're the actor.
- **Read-only staff impersonation.** Safest, but troubleshooting often means trying the thing that fails as the person. Writes are allowed, attributed to the administrator, except for the list above.

## Amendment (sc-329, 2026-12-25): picker, active impersonations, audit filters

- **A picker that needs only `user:impersonate`.** `GET /api/v1/impersonation/candidates?q=` lists (up to 25, by name) the staff members the caller may impersonate, applying `user_refusal` to each, so it shows no one they couldn't already see as. **Settings → Impersonation** uses it; administrators no longer need `user:read` (the users page) to impersonate.
- **Active impersonations and Force End.** `GET /api/v1/impersonation/active` lists those going on now; `POST /api/v1/impersonation/{id}/end` ends one. A new instance permission, **`impersonation:manage`** (no system role but Owner), sees and ends everyone's; without it, holders of `user:impersonate` or `portal:impersonate` see and end only their own. Ending someone else's is recorded as `impersonation.ended` with the reason `forced`, the actor being who ended it and `details.adminId` the administrator who started it. All three are under `/impersonation`, so they're blocked while impersonating.
- **Audit log filters.** `GET /api/v1/audit` takes `impersonated=true` (events whose details name an impersonation), `impersonationId` (one impersonation's events, its start and end included) and `onBehalfOf` (what was done on a person's or portal account's behalf, and their impersonations' starts and ends). Each event carries `onBehalfOfName`. The web app shows an **Impersonating** badge on such events.
- **Blocked pages say so.** The web app doesn't call the blocked secret reads while impersonating: a client's Passwords tab, the git sources on Settings → Development and a connection's event endpoint show "not available while impersonating" instead of an error.


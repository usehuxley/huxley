# ADR-124: Local sign-ins require MFA; staff use passkeys

- **Status:** Accepted (owner's decision)
- **Date:** 2026-12-06

## Context

Until now MFA was optional. People could add an authenticator app (TOTP) or passkeys, and **Settings → Security** could require a second factor per role, per organization or for everyone (design §11.2). Portal accounts could add an authenticator app, and a company could require it (`portal.require_mfa`, ADR-040).

Huxley holds credentials, client data and RMM access, and the agent (ADR-117) raises the stakes. The owner decided that a password must never be enough on its own.

## Decision

- **Every local sign-in needs a second factor.** For staff, "local" means a password. For portal accounts it means a password or an email link. Single sign-on is exempt: the identity provider owns MFA there.
- **Staff use passkeys.** Authenticator apps are no longer a staff second factor. Their secrets are deleted (migration 185), and so are the recovery codes of anyone without a passkey. A staff MFA challenge accepts a passkey or a recovery code. Recovery codes stay as the fallback for a lost device, and come with the first passkey.
- **No passkey yet means the session can only add one.** A correct password from someone without a passkey gives a session that can only add one (the existing `mfa-setup-required` limit). The web app sends them to a passkey setup wizard outside the app shell (sc-242; it used to be their profile), except a new instance's first owner, whose first-run wizard starts with adding one (sc-65). The session can't create an API token either, since a token would outlive the limit.
- **The last passkey stays.** Someone who signs in with a password can't remove their only passkey. An administrator's MFA reset removes all of them, and the person adds a new one at their next sign-in.
- **The MFA policy now covers single sign-on.** Role, organization and "everyone" requirements apply to SSO sessions whose provider didn't report MFA. Those people must add a passkey in Huxley. They may have no password to re-check, so a single sign-on session less than 5 minutes old can add a passkey without one (sc-242). An older one gets `422 sign-in-too-old`, and the app offers **Sign In Again**: a single sign-on with `prompt=login` and `max_age=0`, whose callback is refused unless the ID token's `auth_time` is within those 5 minutes, so the provider's own long-lived session can't stand in for a fresh sign-in. A token with no `auth_time` is refused too (`sso-no-auth-time`, naming the provider): there's deliberately no per-provider way to trust one without it, as nothing would then show the provider asked again (sc-292). The session that started Sign In Again is revoked when the new one starts, if it's the same user's (sc-292). Password sign-ins don't need the policy.
- **Providers without `auth_time` (sc-299).** Each sign-in records whether the provider sent `auth_time`, separately for ordinary sign-ins and Sign In Again, and the provider's settings page warns when it didn't, listing the people who sign in only with it so a grant (below) can be given from there (sc-309; `GET /api/v1/security/sso/providers/{id}/sso-only-users`, which needs `security_policy:manage` and `user:read`). For a person who signs in only with such a provider, an administrator with `user:update` (an owner, for an owner; never for themselves) can issue a **one-time passkey grant**. It lasts 30 minutes, adds at most one passkey (it's used up when the passkey is saved), and works only from a single sign-on session that began after it was issued, so a session someone took earlier can't use it. It stands in for Sign In Again when adding a passkey, and for nothing else: it signs nobody in, and a password session never uses it. Issuing, using and revoking are audited (`auth.passkey_grant_issued`, `_used`, `_revoked`), and the person is told when one is issued. A session from before the grant gets `422 sign-in-before-grant`. A per-provider option to trust `prompt=login` without `auth_time` was considered and not built: it would weaken the rule for everyone at that provider.
- **`auth.public_url` is required to run the API.** Passkeys are bound to it, and without it no one could finish signing in. Every deployment template already sets it.
- **Portal accounts keep their choice.** An authenticator app or a passkey, as they prefer. `portal.require_mfa` goes away, because MFA is always required. Portal passkeys are bound to the portal's public URL, and the last second factor can't be removed.
- **There's no switch to turn this off,** in configuration or in tests. Tests sign in with real passkeys: `huxley-testkit` for Rust (a software authenticator), and `@usehuxley/e2e` for Playwright (Chromium's virtual authenticator for pages, a software key for API contexts).

## Consequences

- Phishing-resistant MFA for every staff password sign-in. ASVS V2.8 and V6 (AAL2, verifier-impersonation resistance) for local staff accounts.
- Staff need a device or browser that supports passkeys. Platform authenticators (Windows Hello, Touch ID, Android, iOS) and FIDO2 security keys all do.
- Anyone who had only an authenticator app adds a passkey at their next sign-in. Pre-1.0, so nothing is kept for compatibility.
- Losing every passkey and every recovery code needs an administrator, as before.

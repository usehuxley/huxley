# ADR-148: Secret links: one-time links for passwords, encrypted in the browser

- **Status:** Accepted
- **Date:** 2026-12-24
- **Related:** [ADR-018](0018-envelope-encryption-with-config-kek-and-per-provider-deks.md) (envelope encryption), [ADR-136](0136-document-signing.md) (portal pages opened by a link)

## Context

Technicians send clients passwords: a new Microsoft 365 account, a Wi-Fi key, a recovery code. Put in an email or a ticket reply, the password stays in mailboxes, ticket history, backups and search indexes for years. Tools like Password Pusher solve this with a link that shows the secret once (or a few times) and then deletes it. MSPs use them alongside their PSA, which means another tool, another place secrets pass through, and nothing in the ticket's audit trail (sc-319).

## Decision

Huxley makes **secret links** itself: the `secret_links` module (on in the Service Desk preset), a `secret_link:*` set of permissions, the **Secret Links** page under Desk, a **Secret Link** button in a ticket's reply box, **Send** on vault items, and the `core.secret_link.create` workflow step.

### Encryption: the key lives only in the link

A secret is encrypted **in the creator's browser** (Web Crypto) with a new random 256-bit AES-GCM key. The server gets the ciphertext and the link's options, never the key. The link is

```
https://<portal>/s/<token>#<key>
```

The `#fragment` isn't sent to servers by browsers, so the portal and API see only the token. The payload is `base64(nonce ‖ ciphertext ‖ tag)` of the JSON `{ v: 1, text?, file?: { name, type, data } }`; the key is base64url without padding. The format is in one place for each language: `packages/ui/src/secret-links.ts` (web and portal) and `huxley_secret_links::seal_payload` / `open_payload` (Rust, with a test opening a payload Web Crypto made).

At rest the ciphertext is **sealed again** with the organization's data key (ADR-018, purpose `secret_link_payload`, bound to the link's id), so a database dump alone doesn't hold even the ciphertext.

The **workflow step** has no browser: it does the browser's part on the server, encrypting with a fresh key it puts in the URL and then drops. The step's input (the secret) and output (the URL with its key) are sealed in the run's history (as for step inputs that use `secrets.*`, shown as `«redacted»`), and steps that use the output are tainted, so neither appears in run views, logs or exports.

### Tokens

A token is `hxl_` and 32 random bytes in base64url (256 bits). Only its SHA-256 is stored (`token_hash`, unique), so the database can't be turned back into links. Looking up a token is by hash; shape-checked first, so junk never touches the database.

### Opening a link

The portal page `/s/{token}` is in the portal's sign-in-free group (like signing links, ADR-136). It loads only the link's state: who sent it (the provider's name), whether it needs a passphrase or a particular contact, views left, the expiry. No other portal data, no navigation. Responses carry `Cache-Control: no-store` and `Referrer-Policy: no-referrer`, and the page is `noindex`.

1. **Retrieval step** (default on, from the settings): the secret is revealed only after a click on **Show the Secret**, so link checkers in mail filters (which fetch links, but don't run scripts or submit forms) don't use up a view. With it off and no passphrase, the page opens the link itself.
2. **Passphrase** (optional, 4–200 characters): hashed with Argon2id. Checked by the server before the ciphertext is released, so a wrong guess gets nothing to work on offline. Ten wrong passphrases expire the link.
3. **Contact** (optional): only that CRM contact, signed in to the portal, may open it. Signed-out visitors are sent to sign in and come back (the key waits in the tab's `sessionStorage`); someone signed in as another contact is told to sign out.
4. **Opening** (`POST /api/portal/v1/secret-links/{token}/open`) locks the row, checks the above, counts a view and returns the ciphertext; the browser decrypts it with the fragment's key. The last view **burns** the link in the same transaction.

The page's two endpoints are rate-limited per client address (30 page loads and 10 opens a minute).

### Expiry deletes the secret

A link ends when its views are used, its time is up (default 24 hours, at most the settings' maximum, 30 days by default and 90 at most), ten passphrases were wrong, or someone **expires** it. Then `payload_sealed` is set to `NULL`: the secret is deleted, not flagged. A check constraint keeps "expired" and "has a payload" mutually exclusive. A sweeper (every minute, in the server's worker role) expires links whose time is up. **Delete** removes the link and its history.

### Audit

`secret_link.created`, `secret_link.opened` (with the client address and user agent), `secret_link.expired` (with why: views, time, manual, passphrase), `secret_link.deleted` and `secret_link.settings_changed` go to the audit log. Every try at opening a link (opened, wrong passphrase, not signed in, wrong contact) is also kept with the link (`secret_link_views`) and shown on its page.

### Who may do what

| Permission | Scope | Allows |
| --- | --- | --- |
| `secret_link:create` | Organization | Make links for an organization; see, expire and delete your own. Technicians have it. |
| `secret_link:manage` | Organization | See, expire and delete everyone's links there. |
| `secret_link:configure` | Instance | Settings → Secret Links. |

While impersonating (ADR-144), links can be listed and viewed but not made, expired or deleted, and a portal session viewing as a contact can't open one. A link made from a vault item also needs `vault:reveal` there (the reveal itself is recorded as usual). The feature is turned on and off as the `secret_links` module.

### Settings

Settings → Secret Links: views by default (1) and at most (10, up to 100), hours by default (24), days at most (30, up to 90), whether links may carry a file and how large (1 MiB, up to 10 MiB), and whether the retrieval step is on by default. Links keep the settings they were made with.

## Consequences

- Secrets sent from Huxley don't stay in mailboxes or ticket history; the ticket keeps only a link that stops working.
- The server can't read a secret made in the browser even while it's live. A server-made one (the workflow step) is in the server's memory while the step runs, and nowhere after.
- A link without its fragment (cut off by a mail client, say) can't be opened; the page says so. Huxley can't show a link again, since it never had the key.
- The portal must have an address (`http.portal_public_url`, or the organization's portal domain): links can't be made without one.
- A mail filter that runs scripts and clicks buttons could still use a view with the retrieval step on; a passphrase or a contact restriction closes that.

## Follow-ups

- ~~**Request a secret**~~: done, see the amendment below.
- ~~Files from a run's storage for the workflow step~~: done (sc-325). `file` takes a `storage.get` output or `{name?, content_type?, base64}`.

## Amendment: request a secret (sc-325)

Staff can send a client a link to a portal page (`/r/{token}`) where the client sends a password or a file, encrypted in their browser.

### Key scheme

A link's key can travel in its `#fragment` because the person who encrypts it is the one who makes the link. For a request it's the other way round: the client encrypts, and staff, perhaps on another device days later, decrypt. So each request gets an **ECIES** key pair:

1. Making a request creates a P-256 key pair (aws-lc-rs). The 65-byte public key is stored as it is; the private key is sealed with the organization's data key (purpose `secret_request_key`, bound to the request's id). The token is `hxr_` and 256 random bits, stored only as its SHA-256.
2. The page gets the public key. The browser (Web Crypto) makes a one-time P-256 key pair, does ECDH with the request's key, and derives an AES-256-GCM key with HKDF-SHA256 (salt: the one-time public key followed by the request's, info `huxley secret request v1`). It encrypts the same JSON as a link (`{v: 1, text?, file?}`) and sends the one-time public key and `base64(nonce ‖ ciphertext ‖ tag)`.
3. The server doesn't decrypt the answer when it arrives. It seals the ciphertext and the one-time key again with the organization's key (purpose `secret_request_payload`) and stores them. It decrypts only when staff with access **Reveal** or **Save to Vault**, both audited.
4. A request takes one answer. Closing it (by hand, by saving, at expiry when unanswered, or 30 days after an answer no one dealt with) deletes the private key and the answer in the same transaction, so nothing sent to it can be read after.

The format is the same in Rust (`huxley_secret_links::requests::seal_for_request`, used by tests) and the browser (`encryptForRequest` in `@usehuxley/ui/secret-links`). A test checks a vector made with Web Crypto.

### Options considered

- **The private key only in the requesting technician's browser** (in IndexedDB, say). Truly end-to-end, but the answer would be lost if they changed browsers or devices, and no one else on the team could read it. Rejected as unusable for a team.
- **No browser encryption: the server seals what arrives.** Simplest, but the plain secret would pass through the portal's server and the API in the clear (in request bodies, possibly in logs). Rejected: it's weaker than links for no gain.
- **ECIES to a server-held key** (chosen). The secret is encrypted before it leaves the client's browser, the server holds the key only as long as the request lives, and decrypting is an audited act by someone allowed to. Like the vault, it trusts the server with the organization's keys; it doesn't claim to be end-to-end.

### Who may do what

The same as links: `secret_link:create` to make requests and see, reveal, close and delete your own; `secret_link:manage` for everyone's. Naming a vault item needs `vault:read`; saving an answer to the vault needs `vault:manage` (and the `vault` module). Saving also takes the saver's own reveal first (sc-378): each reveal is recorded on the request (`secret_request_reveals`, written with the `secret_request.revealed` audit record; until sc-380 the check read the audit log, which retention may prune), and the server refuses with 409 when the saver has none; someone else's reveal doesn't count. While impersonating, requests can be listed and viewed but not made, revealed, saved, closed or deleted, and a portal session viewing as a contact can't answer one. The asker is notified (`secret_request.answered`). *(sc-333: by the Secret links pack; see the amendment.)*

## Amendment (2026-12-26, sc-333): the answered notice is a pack's

Under ADR-011's required packs, answering a request raises a `secret_request.answered` domain event and the built-in **Secret links** pack (`huxley/secret-links`, required by `secret_links`) tells the asker with `core.notify`. The event is metadata only (`requestId`, `label`, `createdById`, `contactId`, `ticketId`, `hasFile`, `portalAccountId`, `link`): never the answer, its key or anything derived from it. There's still no step that reveals an answer or saves it to the vault; those stay with a person, audited.

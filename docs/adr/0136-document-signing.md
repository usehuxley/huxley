# ADR-136: Document signing: envelopes, signers, sealed PDFs

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

Huxley can already take a client's acceptance of a quote in the portal (ADR-065): a typed name, a drawn signature as an image, and the SHA-256 of the quote revision. That covers one document, one signer and no PDF. The product owner asked (sc-210) for proper digital PDF signing, with SignuDoc (MIT, Next.js) as the feature reference: several signers in order, fields placed on the pages, reminders and expiry, an audit trail, a certificate of completion, and a sealed final PDF anyone can check. Only SignuDoc's feature list is used; none of its code.

**Scope agreed with the product owner (2026-12-21):** Huxley's own documents (quotes, agreements, policies) **and** any uploaded PDF. Signers can be portal contacts, staff or plain email addresses. Not in scope: bulk sending from CSV, embedding the signing page in other sites (iframes), FDA 21 CFR Part 11 mode, qualified signatures (eIDAS QES, remote signing services), an "approver" role, and SMS codes.

## Decision

### A module, permissions and scoping

A new module, **`signing`** ("Document Signing"), off by default, needing nothing else (the portal module isn't required: external and staff signers sign through links). Turning it off hides the pages and refuses its API (`module-disabled`); envelopes in flight stop sending reminders but keep their data.

New permissions:

| Permission | Scope | What it allows |
|---|---|---|
| `sign:read` | Org | See envelopes, their audit trails and documents |
| `sign:send` | Org | Create, send, remind, correct and void envelopes; use templates |
| `sign:template:write` | Org | Create, change and delete templates |
| `sign:configure` | Instance | Sealing certificate, timestamping and defaults (Settings → Signing) |

Owner and Administrator hold them (`*`); Technician and Read-only get `sign:read`; Sales gets `sign:read` and `sign:send`. Every envelope and template has an `org_id` and the usual row-level security (`huxley_scope_all() OR org_id = ANY(huxley_scope_ids())`), so a provider's staff see envelopes at their organizations and below, as with quotes. A new envelope's organization is the one it's for (a client, or the provider itself); its contacts are chosen from that organization and those below it. An envelope's organization can't change after it's created (its trail is append-only).

### Data model (migrations 300–309)

- **`sign_envelopes`**: `org_id`, title, message (shown in the email and on the signing page), status, `source_kind` (`upload`, `template`, `quote`, `agreement`, `policy`) and `source_id`/`source_revision`, `template_id`, the original document (`document_key` in storage, `document_sha256`, `page_count`, page sizes in points), options (`require_code`, `reminder_days`, `expires_at`), progress (`current_step`, `sent_at`, `completed_at`, `declined_at`, `voided_at` + reason, `expired_at`, `next_reminder_at`), the results (`final_key`, `final_sha256`, `certificate_key`, `certificate_sha256`, `sealed_at`, `seal_error`), the audit chain head (`audit_hash`, `audit_seq`), `created_by`.
- **`sign_recipients`**: envelope, `org_id` (copied, for RLS), `role` (`signer` or `cc`), `step` (1, 2, …), `kind` (`staff`, `contact`, `external`) with `user_id`/`contact_id`, name and email as sent, status (`waiting`, `sent`, `viewed`, `signed`, `declined`), timestamps (`sent_at`, `viewed_at`, `consented_at`, `signed_at`, `declined_at` + reason), how they were verified, the IP and browser they signed from, the adopted signature and initials (PNG), `last_reminded_at`, `template_role`.
- **`sign_fields`**: envelope, recipient, `kind` (`signature`, `initials`, `date`, `name`, `text`, `checkbox`), page (1-based), `x`, `y`, `width`, `height` as **fractions of the page** (0–1, origin top left, of the page as displayed: crop box, rotation applied), `required`, label, and once signed, `value` and `filled_at`.
- **`sign_links`**: the signing links. Token: 256 random bits, `hxd_` prefix (`hxs_` is taken by sessions), only the SHA-256 kept, with the recipient, how it was issued (`email`, `portal`, `staff`), `expires_at`, `verified_at` (code entered with this link), and code state: `code_hash`, `code_expires_at`, `code_attempts`, `code_sent_at`, `codes_sent`.
- **`sign_events`**: the envelope's audit trail (below).
- **`sign_templates`**: `org_id`, name, description, document (key, SHA-256, pages, sizes), **roles** (`key`, name, step, `cc`), fields (as `sign_fields` but tied to a role key), default message and options.
- **`sign_seal_keys`**: the sealing certificate(s): `source` (`generated` or `uploaded`), certificate chain (DER), private key (PKCS#8, encrypted, below), subject, issuer, serial, `not_before`/`not_after`, `active`, `created_at`. One active at a time.
- **`sign_settings`** (one row): `tsa_url`, default reminder interval and expiry, whether a code is required by default, the signing page's wording of the consent to electronic records.

Files go in storage under `signing/{envelope_id}/…` and `signing/templates/{template_id}/…`.

### Envelope life

`draft` → `sent` → `completed`, or `declined`, `voided`, `expired`. While `draft`, the sender uploads the document (or it's made from a Huxley record or template), adds recipients in steps, and places fields; each signer needs at least one field (a signer with none gets a signature field added on the last page when sent, so no one signs blind). **Sending** checks this, fixes the document's SHA-256 in the trail, and emails the first step's signers. Signers in the same step sign in parallel; when the last one finishes, the next step's signers are emailed. When every signer has signed the envelope is **completed**: the final PDF is produced and sealed (below), and everyone (signers and CC recipients) is emailed it, as a link to download it within 30 days.

- **Decline:** any signer may decline with a reason; the envelope stops (`declined`), the sender and anyone who already signed are told.
- **Void:** the sender (`sign:send`) can void a sent envelope with a reason; outstanding signers are told and their links stop working.
- **Reminders:** every `reminder_days` days (none if empty) the current step's unsigned signers are emailed again, until it expires. A sender can also remind by hand (at most once an hour per signer).
- **Expiry:** at `expires_at` an unfinished envelope becomes `expired`; the sender is told.
- **Correcting:** a sent envelope can't be edited; void it and send a copy ("Copy to New Draft").
- **Deleting:** only drafts.

A worker sweeper (every minute, `huxley_sign::run_sweeper`) sends due reminders, expires envelopes, and retries sealing that failed.

**Notifications.** Two new kinds: `envelope.to_sign` (in the app, for staff whose turn it is; the email is the signing invitation itself) and `envelope.finished` (in the app and by email, for the sender: completed and sealed, declined or expired). An envelope with no sender (a client accepting a quote in the portal, or a workflow sending a template, quote, agreement or policy) tells the quote's owner instead, else the sending workflow's owner (workflows have no owner field: whoever created it; the envelope records `workflow_id`), else the client's account managers (the account team's Account Manager role at the envelope's organization or the nearest above it), else its administrators (sc-223, sc-231).

### Signers

**Kinds.** Staff (a person in Huxley), a portal contact (a contact of the envelope's organization or below), or an external name and email. All are emailed a link; contacts with a portal account also see what's waiting for them under **Documents** in the portal, and staff under **My Signatures** in the app. Signing from the portal or the app mints a short-lived link (one hour) for that person and opens the same signing page: the person is already signed in with MFA (ADR-124), which is recorded as their verification.

**The signing page** is in the portal app (`/sign/{token}`), outside the signed-in area, served by public API routes under `/api/portal/v1/sign/{token}`. It shows the envelope's title, sender and message, then asks for **consent to use electronic records and signatures** (recorded with time, IP and browser), then shows the document page by page with the signer's fields highlighted (rendered with PDF.js). The signer can **download the document** before signing, **decline** with a reason, or fill the fields and **adopt a signature**: drawn with a pointer, or typed and drawn in a handwriting style by the page; either way a PNG (at most 200 KB, at most 1600×600) is what's stamped. Initials the same way. Date fields are filled by Huxley with the signing date (server time, in the envelope's time zone); name fields with the signer's name (editable before sending, recorded as typed). Fields of other signers are shown, read-only, once filled.

**Email codes.** When `require_code` is on, the page asks for a six-digit code emailed to the signer before it shows anything else. Codes are random, kept as SHA-256 over the link's id and the code (the link itself is the secret; with 5 tries the code's 20 bits are enough), last 10 minutes, allow 5 tries (then a new code is needed), and at most 5 codes go out per link per hour, one per minute. A verified link stays verified while it lasts. The code proves the signer controls the mailbox *at signing time*, which matters when a link has been forwarded; the trail records `email_code` as the verification. Staff and portal signers opening from inside the app are recorded as `huxley_sign_in`/`portal_sign_in` and aren't asked for a code.

**Links.** Emailed links last until the envelope ends (completed, declined, voided, expired); the recipient row is checked on every request, so voiding or reassigning ends them at once. Unknown, expired and tampered tokens all answer 404. The public routes share a per-IP limiter (60 requests a minute per IP across signing routes, separate tighter limits on code sending and checking). Every request re-reads the envelope in a transaction scoped to the envelope's organization (`OrgScope::Orgs`), never `System`.

### The audit trail

Each envelope has its own **hash-chained trail** (`sign_events`): `seq`, time, kind (`created`, `sent`, `emailed`, `viewed`, `consented`, `code_sent`, `code_verified`, `downloaded`, `signed`, `declined`, `reminded`, `voided`, `expired`, `completed`, `sealed`), recipient, staff actor, IP, browser (user agent), verification method and details (field values' hashes, the document SHA-256 at that moment). `hash = SHA-256(prev_hash ‖ canonical JSON of the event)`, the first `prev_hash` being the envelope id's hash; rows are insert-only (a trigger refuses updates and deletes, as for `audit_events`). The envelope keeps the head.

It ties into Huxley's own audit chain (ADR-086) at the points that matter: `sign_envelope.sent`, `.voided`, `.completed` (with the trail's head hash and the final PDF's SHA-256) and `.sealed` are ordinary `audit_events`, so the instance's sealed chain fixes each envelope's trail head at completion; changing the trail afterwards breaks both. Signers' own actions are in the envelope trail only (they aren't Huxley users). `GET /api/v1/sign/envelopes/{id}/audit` returns the trail with a `valid` flag from re-hashing it.

### The final PDF

When complete, in a worker-friendly blocking task:

1. **Stamp** the fields onto the original: for each page with fields, an overlay is drawn with Huxley's PDF writer (`huxley-reports`, same fonts and image handling as reports) at that page's size, and added to the page as a form XObject, transformed for the page's crop box and rotation. Signatures and initials are the adopted images; text, names and dates are text; checkboxes are a tick. The original page content isn't changed otherwise.
2. **Append the certificate of completion**: pages laid out with the report markup: envelope id, title, document name and SHA-256 of the original, sender, each recipient (name, email, kind, step, verification, IP, browser, viewed/consented/signed times, their signature image), and the trail's events with the head hash. The certificate is also kept as its own PDF.
3. **Seal** the result (PAdES, below) and store it; store its SHA-256 on the envelope; record `sealed`.

If any step fails, the envelope is still `completed` (everyone has signed), `seal_error` says why, and the sweeper retries; the envelope page shows "Sealing failed" with the reason and a **Retry** button for `sign:send`.

### Sealing: PAdES

The seal is an approval signature from the instance, not from the signers: it says *Huxley produced this file and it hasn't changed since*. Signers' consent is evidenced by the trail and certificate, as in SignuDoc and most e-signature services (advanced/simple electronic signatures, not QES).

- **Format:** a PDF signature field (invisible), `/Filter /Adobe.PPKLite`, `/SubFilter /ETSI.CAdES.detached`, `/ByteRange` over the whole file but the `/Contents` hole, a DocMDP certification (`/P 1`: no changes allowed), and a detached CMS `SignedData` (RFC 5652): SHA-256 digest, signed attributes `contentType`, `messageDigest` and `signingCertificateV2` (ESS, RFC 5035), no `signingTime` (PAdES puts the time in `/M`): **PAdES baseline B-B**.
- **Timestamp (B-T):** with a TSA URL set, an RFC 3161 request (SHA-256 of the signature value, a nonce, `certReq`) is posted; the token is checked (status granted, imprint and nonce match) and added as the `signatureTimeStampToken` unsigned attribute. If the TSA fails, sealing fails and is retried; it isn't silently downgraded.
- **Keys:** at first use Huxley generates an **ECDSA P-256** key and a self-signed certificate (`CN=<instance name> Document Seal`, 10 years, key usage `digitalSignature, nonRepudiation`, EKU document signing `1.3.6.1.4.1.311.10.3.12` and `id-kp-documentSigning` `1.3.6.1.5.5.7.3.36`). Readers show a self-signed seal as "validity unknown" until the certificate is trusted, so operators can instead **upload a PKCS#12** (`.p12`/`.pfx`, with password) from a CA their recipients trust (e.g. an AATL or document-signing certificate). RSA (2048+) and ECDSA P-256/P-384 keys are accepted; the chain in the file is embedded. The private key is kept as PKCS#8 encrypted with `huxley_crypto` (envelope encryption under the top organization's data key, AAD bound to `sign_seal_key` and the row id); the PKCS#12 password isn't kept. Uploading and generating are audited (`sign_seal_key.created`). Signing uses aws-lc-rs (constant-time RSA and ECDSA); the `rsa` crate is not used with private keys, so RUSTSEC-2023-0071's reasoning in `deny.toml` still holds.
- **Not post-quantum:** PDF readers don't verify ML-DSA signatures yet, so the seal stays classical; the trail's hash chain and Huxley's audit chain (ADR-086, ADR-120) are what hold up long term.
- **Crates:** `lopdf` (MIT) to read and rewrite PDFs; RustCrypto `cms`, `der`, `x509-cert`, `spki`, `const-oid` (Apache-2.0/MIT) for CMS and RFC 3161 structures; `p12-keystore` (MIT/Apache-2.0) to read PKCS#12 (PBES2 and legacy 3DES/RC2 files); `rcgen` (already used) for the self-signed certificate. All pass `cargo deny`.

### Verify

A **Verify** page (portal `/verify`, no sign-in, and **Signing → Verify** in the app) takes a PDF, hashes it **in the browser** (Web Crypto) and asks `POST /api/portal/v1/sign/verify` with only the SHA-256. If it matches an envelope's final PDF or certificate, it answers the envelope's title, status, completion and sealing time, the signers' names and when each signed, and the trail head; otherwise "No document signed with Huxley matches this file". Rate-limited per IP. The file never leaves the browser. (A PDF reader checks the seal itself; this page checks the file is exactly the one Huxley issued.)

### Uploaded PDFs are untrusted

- At most 25 MB and 200 pages; must start with `%PDF-`; encrypted PDFs (other than with an empty user password, which are opened and rewritten unencrypted) and PDFs with XFA forms are refused with a clear message.
- Parsed with `lopdf`, which bounds nesting depth and decompressed stream size, inside `spawn_blocking` with `catch_unwind`; anything it can't read is refused ("This PDF can't be read").
- Uploads go through the malware scanning hook (`huxley_db::scans`, new source `signing`): an envelope can't be sent, and its document can't be downloaded, until the scan clears it, when scanning is on.
- The signing page renders documents with PDF.js with scripting off (`isEvalSupported: false`, no `enableScripting`); PDF JavaScript, links and form actions never run. The stamped output keeps the original's objects; we don't try to strip active content beyond refusing XFA.
- Existing signatures in an uploaded PDF are invalidated by our rewrite; the upload says so ("This PDF is already signed; signing it here will replace those signatures") and the sender must confirm.

### Templates

A template is a document with **roles** (e.g. "Client", "Account Manager"; each with a step, or CC) and fields per role. **Use Template** makes a draft: the sender fills in who takes each role; fields are copied to those recipients. Templates are made from an uploaded PDF in the same field placer, or saved from an envelope ("Save as Template").

### Huxley's own documents

- **Quotes:** **Send for Signature** on a sent quote makes an envelope from the quote's PDF (the revision sent, as the portal shows it), with a **signature page** appended by Huxley (one block per signer: signature, name, date fields at known places), signer = the quote's contact by default. And Settings → Sales gets **Require a Signature to Accept Quotes**: then the portal's **Accept** (after choosing options) creates an envelope for that revision with the contact as signer and opens the signing page; on completion the quote is accepted exactly as today (`quotes::decide`, which wins the opportunity), with the options chosen and the signer's name, and `sales_quote_signatures` points at the envelope. Declining the envelope leaves the quote **Sent** (the contact can still decline the quote itself). If the quote changes (new revision) the envelope is voided.
- **Agreements** get a PDF (a new built-in report kind, `agreement`: terms, recurring charges, dates) and **Send for Signature** the same way; the agreement page lists its envelopes and signed copies.
- **Policies** (GRC) get a PDF of the published version (a built-in report kind, `policy`) and **Send for Signature**, to the same people **Ask Them to Read It** names (one signature block each, all in step 1, at most 100). When the envelope completes, every signer who is a contact or staff user has read that version: a pending attestation is completed, or one is added, with `attested_via = 'signature'` and `envelope_id`; ones already read are left alone (sc-223).

The engine raises the events below for all of them; anything further (mark an agreement active, start onboarding) is a workflow.

### Workflows

- **Events** (outbox, usable as event triggers): `envelope.sent`, `envelope.viewed`, `envelope.signed` (one signer), `envelope.completed` (sealed, with the final PDF's SHA-256), `envelope.declined`, `envelope.voided`, `envelope.expired`. Payload: envelope id, title, organization, source kind and id, template id, and for signer events the recipient (name, email, kind, step).
- **Steps:** `core.sign.send` (from a template with roles filled, or from a `source` (`{ quote | agreement | policy: id }`, at the run's organization or below, as `POST /sign/from-*` makes them) with `recipients`, message, options; returns the envelope id; the run's organization bounds the envelope's organization like other steps), `core.sign.void` (envelope id, reason), and `core.sign.get` (status and recipients, for waiting loops). They check the module is on at the organization.

### API

Staff, under `/api/v1/sign` (all module-gated, `sign:*` checked at the envelope's organization):
`GET/POST /envelopes`, `POST /envelopes/upload` (multipart PDF → draft), `GET/PATCH/DELETE /envelopes/{id}`, `PUT /envelopes/{id}/recipients`, `PUT /envelopes/{id}/fields`, `POST /envelopes/{id}/send|void|remind|copy|reseal`, `GET /envelopes/{id}/document|final|certificate|audit`, `POST /envelopes/{id}/save-template`, `GET /mine` + `POST /mine/{recipient}/open` (staff signing), templates CRUD + `POST /templates/{id}/use`, `GET/PUT /settings`, `POST /settings/seal/generate|upload`.

Portal (signed in): `GET /api/portal/v1/sign/mine`, `POST /api/portal/v1/sign/mine/{recipient}/open`.
Public (no session, token in path, rate-limited, in the openapi_security PUBLIC list): `GET /api/portal/v1/sign/{token}`, `POST …/code`, `POST …/code/verify`, `POST …/consent`, `GET …/document`, `GET …/final`, `POST …/sign`, `POST …/decline`; `POST /api/portal/v1/sign/verify`.

### Slices

1. Core: crate `huxley-sign` (PDF reading, stamping, certificate, PAdES sealing, TSA), migrations, module, permissions, staff API for uploaded envelopes, sweeper, emails, audit trail.
2. Signer flow: public signing API and portal signing page, codes, signature capture, portal **Documents** and staff **My Signatures**.
3. Staff UI: envelopes list and detail, field placer, templates, Settings → Signing, Verify page.
4. Huxley documents and workflows: quotes (send + portal acceptance), agreements, policies, `core.sign.*` steps, events, docs.

## Consequences

- One signing service for every document, with an evidence trail that stands alone (certificate) and is anchored in Huxley's audit chain.
- A self-signed seal proves integrity but shows as "unknown" in Acrobat until trusted; operators who need a green tick upload a CA-issued certificate. Long-term validation (B-LT/B-LTA: embedded revocation data, archive timestamps) isn't done.
- These are simple/advanced electronic signatures. They don't meet eIDAS QES, Part 11 or similar regimes, and the docs say so.
- Codes go by email only; a signer whose mailbox is compromised can be impersonated (as with any emailed link).
- The quote acceptance from ADR-065 stays for instances that don't require a signature.

## Amendment (2026-12-26, sc-333): who hears how an envelope ended is a pack's

Under ADR-011's required packs, the "how it ended" notice (signed and sealed, declined, expired) is the built-in **Signing** pack's `notify-envelope-finished` workflow (`huxley/signing`, required by `signing`), not code. `envelope.completed`, `envelope.declined` and `envelope.expired` carry `ownerId` (the sender; for an envelope with none, the quote's active owner, else the sending workflow's active creator) and `link`. With no `ownerId`, the workflow tells `account_team:Account Manager`, with `fallback: role:admin`, so the account manager role is named in the workflow (where MSPs can change it) rather than matched by name in SQL. The "your turn to sign" notice for staff signers stays in code: it's part of the signing protocol.

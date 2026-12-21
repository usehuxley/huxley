# Document signing

Document signing sends PDFs to people for their electronic signature: your own documents (quotes, agreements, policies) or any PDF you upload. Signers can be your staff, a client's contacts, or anyone with an email address. When everyone has signed, Huxley stamps the signatures onto the document, adds a certificate of completion, and seals both so anyone can check they haven't changed.

**Who this is for:** anyone who sends documents for signature (sales, account managers, service delivery), and the people who sign them.

**Before you start:**

- The **Document Signing** module must be on (it needs **CRM**).
- The portal's address must be set (`HUXLEY_HTTP__PORTAL_PUBLIC_URL`, or the client's own portal address): signing links open on the portal.
- To see envelopes you need **view envelopes** (`sign:read`). Technicians and Read-only have it.
- To send them you need **send for signature** (`sign:send`). The Sales role has it.
- To keep templates you need `sign:template:write`; to change the settings and the sealing certificate, `sign:configure`.

## How signing works

A document sent for signature is an **envelope**: the PDF, who signs it, where their fields go, and a message.

- **Signers** sign in **steps**. Everyone in step 1 gets the email at once; when they've all signed, step 2 gets it, and so on. **CC** recipients sign nothing and get the signed copy at the end.
- **Fields** are placed per signer: **Signature**, **Initials**, **Date Signed**, **Name**, **Text** and **Checkbox**. Each can be required or optional. A signer without a signature field gets one at the end of the document.
- Each signer gets their own link by email. Links are kept only as fingerprints, so nobody (staff included) can read them back. They stop working as soon as the envelope ends.
- If the envelope asks for it, signers must type a six-digit **code** emailed to them before they see anything. This proves they read that mailbox at the time they sign, even if the link was forwarded.
- Before signing, each signer agrees to use electronic records and signatures. Huxley records when they agreed, from which address and browser, and how they were verified.

An envelope is **Draft** until it's sent, then **Out for Signature**, and finally **Completed**, **Declined** (a signer refused, with a reason), **Voided** (you stopped it) or **Expired** (not everyone signed in time). Envelopes expire after 30 days unless you choose otherwise, and unsigned signers get reminders if you ask for them.

## Signing a document

See [Sign a document](portal.md#sign-a-document) in the portal guide: signers follow the emailed link, agree, fill their fields, adopt a drawn or typed signature, and click **Finish**. They can **Download** the document first or **Decline to Sign** with a reason.

## The signed copy

When the last signer finishes, Huxley:

1. Stamps every field onto the document, in the right place even on rotated pages.
2. Adds a **certificate of completion**: who signed, when, from where, how they were verified, their signatures, and the envelope's audit trail.
3. **Seals** the result with the instance's sealing certificate (a PAdES signature that PDF readers show), and timestamps it if a timestamp authority is set.
4. Emails everyone a link to **Download the Signed Copy** for 30 days.

The certificate of completion is also kept and sealed on its own.

### Verify a signed copy

Anyone can check a signed copy on the portal at `/verify` (**Verify a Signed Document**). They choose the PDF; their browser works out its SHA-256 fingerprint, and only that is sent. If it matches a signed copy or certificate, the page shows the document's title, who signed it and when. Any change to the file, even one byte, shows **Not Found**.

## Technical details

### Audit trail

Every envelope has its own hash-chained trail: created, sent, emailed, viewed, consented, code sent and verified, downloaded, signed, declined, reminded, voided, expired, completed and sealed. Each event records the signer, address and browser, and its hash covers the one before it, so changing or removing an event breaks the chain. The trail's last hash is printed on the certificate of completion. Sending, voiding, completing and sealing are also in Huxley's audit log.

### Sealing

The seal is a PDF certification signature (`ETSI.CAdES.detached`, no changes allowed after it). By default Huxley makes a self-signed ECDSA P-256 sealing certificate the first time it needs one. To have PDF readers trust it, upload your own certificate as a PKCS#12 file (RSA 2048-bit or larger, or ECDSA). With an RFC 3161 timestamp authority set, seals are timestamped (PAdES B-T). If sealing or the timestamp fails, Huxley tries again with backoff and the envelope shows the error. It never seals without the timestamp you asked for.

### Uploaded PDFs

Uploads can be up to 25 MB and 200 pages. Encrypted PDFs and XFA forms are refused. Uploads are scanned for malware like other files, and a document that's held by the scan can't be sent.

### Events

Envelopes raise `envelope.sent`, `envelope.viewed`, `envelope.signed`, `envelope.completed`, `envelope.declined`, `envelope.voided` and `envelope.expired`, which workflows can start on. Their payload has the envelope's id, title, status, source, organization and, for signer events, the recipient.

### API

Staff routes are under `/api/v1/sign`: envelopes, recipients, fields, sending, templates and settings. The signing link's routes are under `/api/portal/v1/sign/{token}`, and Verify is `POST /api/portal/v1/sign/verify`. See the [API reference](https://docs.usehuxley.io/api/reference/).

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
- **Fields** are placed per signer: **Signature**, **Initials**, **Date signed**, **Name**, **Text** and **Checkbox**. Each can be required or optional. A signer without a signature field gets one at the end of the document.
- Each signer gets their own link by email. Links are kept only as fingerprints, so nobody (staff included) can read them back. They stop working as soon as the envelope ends.
- If the envelope asks for it, signers must type a six-digit **code** emailed to them before they see anything. This proves they read that mailbox at the time they sign, even if the link was forwarded.
- Before signing, each signer agrees to use electronic records and signatures. Huxley records when they agreed, from which address and browser, and how they were verified.

An envelope is **Draft** until it's sent, then **Out for signature**, and finally **Completed**, **Declined** (a signer refused, with a reason), **Voided** (you stopped it) or **Expired** (not everyone signed in time). Envelopes expire after 30 days unless you choose otherwise, and unsigned signers get reminders if you ask for them.

## Send a document for signature

1. Go to **Business → Signing** and click **New Envelope**.
2. Choose who it's **For** (a client, or your own organization for internal documents), give it a **Title**, choose the **PDF** and click **Upload**. The draft opens.
3. Under **Details**, add a **Message** for the email and signing page, and if you like **Remind every (days)**, **Sign by** and **Ask signers for an emailed code**. Click **Save Details**.
4. Under **Recipients**, click **Add Recipient** for each person. Choose the **Step** and the **Role** (**Signer** or **CC**), then **Who**: **A contact** of the organization, **Staff**, or **Someone else** by name and email. Click **Save Recipients**.
5. Under **Fields**, choose a signer and a kind of field, then click the page where it goes. Drag a field to move it and drag its corner to resize it. Select a field to change its signer, its **Label** or whether it's **Required**, or to **Remove Field** (or press Delete). Click **Save Fields**.
6. Click **Send for Signature**, then **Send**.

When an envelope ends (signed and sealed, declined or expired), whoever sent it gets a notification, from the built-in **Signing** pack's **Tell senders how an envelope ended** workflow (installed at the top organization when signing is turned on; see [Packs](packs.md#built-in-packs)). Change it to tell someone else. If it's been taken away, the **Signing** page says **Signing isn't set up**, and people who can install packs click **Install** there to put it back. Some envelopes have no sender: one a client started from the portal by accepting a quote, and one a workflow sent (a template, quote, agreement or policy). The notification then goes to the quote's owner for a quote; for one a workflow sent, to the person who created that workflow; otherwise, or if they're no longer active, to the client's account managers (the **Account Manager** role on the account team, or on the nearest organization above the client that has one), or if there are none, to the client's administrators.

Once it's sent, the envelope page shows each signer's status, when they signed and how they were verified, and the **Audit Trail**. **Chain Intact** means every event in the trail still links to the one before it. From here you can:

- **Remind** signers who haven't signed yet. Anyone emailed in the last hour is skipped.
- **Void** the envelope, with a reason. Its links stop working, and everyone still due to sign is told why.
- Download the **Original**, and when it's complete, the **Signed Copy** and **Certificate**.
- **Copy** it into a new draft, for example to send a corrected version.
- **Try Sealing Again** if sealing failed (for example, the timestamp authority was down). Huxley also retries on its own.

A draft you don't need can be removed with **Delete Draft**.

### Templates

A template is a PDF with its signers' **roles** (for example Client and Provider) and their fields already placed. Go to **Business → Signing Templates**, click **New Template** and upload the PDF, or click **Save as Template** on any envelope.

On a template, set its **Name**, **Envelope title**, **Message** and defaults, add roles with **Add Role** (turn on **CC** for roles that only get a copy), place each role's fields, and click **Save Template**.

To send one, click **Use Template**, choose who it's **For**, and fill each role with **Staff** or **Someone by email**. **Create Draft** makes an envelope you can check (and change recipients on, including picking contacts) before you send it.

### My Signatures

**Business → My Signatures** lists documents sent to you for signature. Click **Review and Sign** to open the signing page, or **Open** to see one you've signed.

## Quotes

There are two ways to have a quote signed (both need the **Sales** module):

- **Send for Signature** on a sent quote opens a draft envelope: the quote's PDF as the client sees it (without your costs), with a **signature page** added where each signer's signature, name and date go, and the quote's contact as the signer. Check it and send it as any other envelope. When everyone has signed, the quote is accepted with the options that were selected when it was sent.
- **Require a signature to accept quotes** (in **Settings → Signing**) changes the portal: instead of drawing a signature on the quote page, the client chooses their options and clicks **Review and Sign**. Huxley makes an envelope for them and opens it. When they finish, the quote is accepted with the options they chose, and the quote page links to the signed copy.

If the quote changes before it's signed (saved as a new revision, or accepted or declined another way), its envelopes are voided, and drafts are deleted. A client who declines the envelope leaves the quote **Sent**: they can still decline the quote itself.

## Agreements

On a client's **Agreements** tab, **Send for Signature** next to an agreement opens a draft envelope with the agreement's PDF (its term, renewal, what it covers, recurring charges, rates and notes) and a signature page with two blocks, one for each side. Add the signers in **Recipients**, place their fields on the blocks, and send it. You need the **Contracts** module and permission to read agreements there.

The PDF uses the built-in **Agreement** report. To change its layout, duplicate it in **Reports** and make your copy the default for agreements (see [Reports](reports.md)).

## Policies

A published policy can be signed as a document, instead of (or as well as) being marked read. On the policy's page (**Compliance → Policies**), under **Who's Read It**, choose the people as you would to ask them to read it (contacts at the client, staff teams, staff), then click **Send for Signature**. A draft envelope opens with the policy's published version as a PDF and a signature page with a block for each of them, all signing in step 1. Check it and send it.

When everyone has signed, each signer who is a contact or a member of staff counts as having read that version: **Who's Read It** shows them as **Signed**, with a link to the **Signed copy**. People who had already read it stay as they were. You need the **Compliance** module, permission to ask people to read policies (`grc:assess`) and **send for signature** there. An envelope can go to at most 100 people.

The policy's **PDF** button downloads the same PDF. It uses the built-in **Policy** report, which you can duplicate and change like any other.

## Settings

**Settings → Signing** (needs `sign:configure`):

- **Expire after (days)** and **Remind every (days)** are the defaults for new envelopes.
- **Ask signers for an emailed code by default** turns on the code for new envelopes.
- **Require a signature to accept quotes** has clients accept quotes in the portal by signing them as documents. See [Quotes](#quotes).
- **Timestamp authority** is an RFC 3161 server's address, such as `http://timestamp.digicert.com`. When it's set, every seal is timestamped, so the signature stays checkable after the sealing certificate expires.
- **Consent** is what signers agree to before they sign. Leave it empty for the built-in wording.

The **Sealing Certificate** card shows the certificate that seals signed copies. By default Huxley makes a self-signed one. PDF readers still show whether the document changed, but they don't trust a self-signed certificate on their own. To have them trust it, click **Upload Certificate** and upload a PKCS#12 file (`.p12` or `.pfx`) and its **Password** from a certificate authority, such as a document signing certificate on the Adobe Approved Trust List. **Make a New Self-Signed Certificate** replaces the current one. Documents already sealed stay valid.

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

Envelopes raise `envelope.sent`, `envelope.viewed`, `envelope.signed`, `envelope.completed`, `envelope.declined`, `envelope.voided`, `envelope.expired`, `envelope.reminded` (signers were reminded, by hand, on schedule or by a workflow; with `reminded` and their `emails`) and `envelope.expiring` (once, three days before a sent envelope expires; with `expiresAt` and `waitingFor`, the signers who haven't signed), which workflows can start on. Their payload has the envelope's id, title, status, source, organization and, for signer events, the recipient. `envelope.completed`, `envelope.declined` (with `reason`) and `envelope.expired` also have `ownerId`, who it belongs to (its sender, else the quote's owner or the sending workflow's creator; none if there's no one active), and `link`.

Workflows can also send documents for signature with **Send for signature** (`core.sign.send`): a template with its roles filled, or a quote, agreement or policy (`source: { quote: <id> }`, `{ agreement: <id> }` or `{ policy: <id> }`) at the run's organization or below, sent as its PDF with a signature block for each of its `recipients`. They can also stop an envelope with **Void an envelope** (`core.sign.void`), and read one with **Get an envelope** (`core.sign.get`). See [Workflows](workflows.md). For example, a workflow started by `envelope.completed` can check `sourceKind` and `templateId` and mark an onboarding ticket done.
**Remind signers** (`core.sign.remind`) emails an envelope's signers who haven't signed yet their link again, as **Remind** does (each at most once an hour), or only `recipient_id`. Output: `{ reminded }`.

### API

Staff routes are under `/api/v1/sign`: envelopes, recipients, fields, sending, templates and settings. The signing link's routes are under `/api/portal/v1/sign/{token}`, and Verify is `POST /api/portal/v1/sign/verify`. `POST /api/v1/sign/from-quote/{id}`, `POST /api/v1/sign/from-agreement/{id}` and `POST /api/v1/sign/from-policy/{id}` (with the people to sign it) start an envelope for a quote, an agreement or a policy; `GET /api/v1/grc/policies/{id}/pdf` downloads a policy's PDF; in the portal, `GET /api/portal/v1/quotes/{id}/signing` says whether accepting means signing and `POST /api/portal/v1/quotes/{id}/sign` opens it for signing. See the [API reference](https://docs.usehuxley.io/api/reference/).

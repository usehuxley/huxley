# Secret links

A secret link gives someone a password, a recovery code or a small file without putting it in an email or a ticket. The link opens a page on your client portal that shows the secret a set number of times (once, by default) until it runs out of time (a day, by default). Then the secret is deleted. Huxley can't read the secret: it's encrypted in your browser, and the key is only in the link.

**Who this is for:** technicians who send clients passwords, and administrators who set the limits.

**Before you start**

- The **Secret Links** module (`secret_links`) must be on (**Settings → Modules**). It's in the Service Desk preset.
- The portal's address must be set (`HUXLEY_HTTP__PORTAL_PUBLIC_URL`, or the client's own portal address): links open on the portal.
- To make links you need **make secret links** (`secret_link:create`) for the client. Technicians have it. With it you see, and can expire, the links you made.
- To see and expire everyone's links for a client you need `secret_link:manage`.
- To change the defaults and limits you need `secret_link:configure`.

## Make a secret link

1. Go to **Desk → Secret Links** and click **New Secret Link**.
2. Choose who it's **For** (the client).
3. Type the **Secret**, or click **Generate a Password**. You can add a **File** too (up to 1 MiB, by default).
4. Choose how many **Views** it allows and when it **Expires**.
5. Optionally:
   - a **Passphrase**: whoever opens the link must type it. Tell it to them another way, such as by phone.
   - a **Label**, to tell your links apart. It's never shown on the link.
   - **Ask for a click before showing it**: on by default. Email security filters open links to check them; with this on, they don't use up a view.
6. Click **Make Link**, then **Copy**, and send the link.

The link is shown only once. Huxley never has its key, so it can't show the link again: if you lose it, expire it and make another.

<Screenshot alt="The New Secret Link dialog: For, Secret with Generate a Password, File, Views 1, Expires after 1 day, Passphrase, Label, and the 'Ask for a click' switch" />

### From a ticket

Click **Secret Link** under the reply box. The link is for the ticket's client, and you can choose **Only the requester can open it, signed in to the portal**. Click **Insert Link**: the link goes into your reply where the cursor is (the reply becomes a public one). The link is listed with the ticket's reference as its label.

### From the vault

Click **Send** on a password in a client's **Passwords** tab. It's revealed to your browser (with a reason, recorded as for any reveal), and the dialog opens with the username and password filled in. See [Credential vault](vault.md).

### From a workflow

The **Make a secret link** step (`core.secret_link.create`) makes one for a password a workflow has, such as a new user's first password, or for a file, and returns its `url` to send in an email or ticket step. The URL and the secret are kept encrypted with the run and shown as `«redacted»`. See [Workflows](workflows.md).

```yaml
- id: link
  type: core.secret_link.create
  with:
    text: "{{ steps.create_user.output.password }}"
    label: "New user {{ inputs.email }}"
    contact_id: "{{ inputs.contact_id }}"
    expires_in: 72h
- id: tell
  type: core.email
  with:
    to: "{{ inputs.manager_email }}"
    subject: Your new user's password
    text: "Open this link to see it (once): {{ steps.link.output.url }}"
```

To send a file, give `file`: the output of a **Get Object** step (`storage.get`) as it is, or an object with the content as `base64` and an optional `name` and `content_type`. The file's name defaults to the last part of its `key`. Files must be allowed in Settings → Secret Links and fit the size limit there.

```yaml
- id: export
  type: storage.get
  storage: client-backups
  with: { key: "exports/{{ inputs.client }}/recovery-keys.csv", as: base64 }
- id: link
  type: core.secret_link.create
  with:
    file: "{{ steps.export.output }}"
    label: BitLocker recovery keys
```

## Request a secret

To ask a client for a password or a file, click **Request a Secret**: on **Desk → Secret Links**, in a ticket's reply box, or **Request** on a vault item. Say what you need in the **Message** (they see it), choose how long the request waits, and whether they may send a file. From a ticket you can let only the requester answer, signed in to the portal. The link opens a page on the client portal; send it to them (from a ticket, **Insert Link** puts it in your reply).

When they answer, you're told (a **Secret request answered** notification, from the built-in **Secret links** pack's workflow, installed when secret links are turned on; if it's been taken away, the Secret Links page says **Secret links isn't set up**, with an **Install** button), and the request shows as **Answered** under **Requests** on the Secret Links page. Open it to:

- **Reveal** what they sent (logged), then **Copy** it or download the file.
- **Save to Vault**: what they sent goes to the vault item the request was made for, or to a new item (type its name; it defaults to the label). Text becomes the item's secret, and a file becomes the item's file, encrypted the same way (see [Credential vault](vault.md#files)). It's then deleted from the request. Needs `vault:manage` there. You have to **Reveal** it yourself first, so you check what they sent: until you do, **Save to Vault** is off ("Reveal the answer first"). Someone else's reveal doesn't count. Once the request ends (closed, or kept past the keep period), what they sent is deleted and can't be saved: send a new request. Only a person can save an answer, never a workflow.
- **Close Now**: the link stops working and anything they sent is deleted.
- **Delete** the request.

A request takes one answer. One no one answers ends when its time is up. An answer is deleted if no one saves it or closes the request in time: after 30 days, unless **Keep answered requests (days)** in Settings → Secret Links says otherwise. The request shows the date. You need `secret_link:create` to make requests and see your own, and `secret_link:manage` to see everyone's.

A workflow can ask too, with **Ask for a secret** (`core.secret_request.create`): give the `message`, and optionally a `label`, `contact_id`, `ticket_id`, `allow_file` and `expires_in`. Its output's `url` (sealed in the run's history) is the link to send them. What they send never reaches the workflow: as for any request, only a person can reveal it or save it to the vault.

## Follow your links

**Desk → Secret Links** lists your links (and everyone's, with `secret_link:manage`), newest first, with whether each is **Live**, **Opened**, **Expired** or expired by hand, and its views. Switch on **Live only** or **Mine only** to narrow it.

Open a link to see what protects it and every try at opening it: when, the outcome (**Opened**, **Wrong passphrase**, **Not signed in**, **Signed in as someone else**), the IP address and the browser.

- **Expire Now** stops a live link and deletes its secret. Use it if you sent the link to the wrong person.
- **Delete** removes the link and its history.

## What the person sees

The link opens a page on the client portal with your name, how many times it can still be opened and until when. Nothing else from the portal is shown. They click **Show the Secret** (and type the passphrase, if there is one), then **Copy** or download the file. If only a particular contact may open it, they sign in first and come back to the page. See [Portal](portal.md#open-a-secret-link).

The secret is gone as soon as the last view is used, the time is up, someone expires the link, or ten wrong passphrases are typed.

## For administrators

**Settings → Secret Links** sets:

| Setting | Default | Limit |
| --- | --- | --- |
| Views by default | 1 | the most views |
| Most views | 10 | 100 |
| Lasts by default (hours) | 24 | the most days |
| Lasts at most (days) | 30 | 90 |
| Links may carry a file | on | |
| Largest file (KiB) | 1,024 | 10,240 |
| Ask for a click before revealing, by default | on | |
| Keep answered requests (days): what a client sent with a [secret request](#request-a-secret) is deleted after this, unless it's saved to the vault or the request is closed first | 30 | 1 to 90 |

Links keep the settings they were made with. To turn secret links off, turn off the module.

## Technical details

### Encryption

The browser encrypts the secret with a new random 256-bit AES-GCM key and sends only the ciphertext. The key is in the link's `#fragment`, which browsers don't send to servers. Huxley encrypts the ciphertext again with the organization's data key before storing it. The workflow step, which has no browser, encrypts on the server with a fresh key it puts in the URL and then forgets. See [ADR-148](adr/0148-secret-links.md).

The link's token (`hxl_…`, 256 random bits) is stored only as a hash. A passphrase is stored as an Argon2id hash and checked by the server before it hands out the ciphertext.

Requests work the other way round. Each one gets its own P-256 key pair: the public key is on the request's page, and the private key is kept encrypted with the organization's data key. The client's browser makes a one-time key pair of its own, agrees a shared secret with the request's key (ECDH), turns it into an AES-256-GCM key with HKDF-SHA256, and encrypts the answer with it, in the same format as a link. Huxley stores the result, encrypted again with the organization's key, and decrypts it only when someone with access reveals or saves it. Closing a request, saving its answer or its time running out deletes the private key, so nothing sent to it can be read after that. The request's token (`hxr_…`) is stored only as a hash.

### When a secret is deleted

When a link is used up, expired or ten passphrases were wrong, its ciphertext is deleted in the same transaction. A sweeper deletes the ones whose time is up every minute. A deleted link takes its history with it.

### Protection on the page

The portal page and its API answer with `Cache-Control: no-store` and `Referrer-Policy: no-referrer`, and ask search engines not to index it. Each client address may load link pages 30 times a minute and open links 10 times a minute. The same limits apply to request pages and answers.

### While impersonating

Someone impersonating a staff member can see their links and requests but not make, expire or delete them, or reveal or save an answer. Someone viewing the portal as a contact can't open a link or answer a request either: that would act on the contact's behalf. See [ADR-144](adr/0144-impersonation.md).

### Audit

`secret_link.created`, `secret_link.opened` (with the IP address and browser), `secret_link.expired` (with why: `views`, `time`, `manual` or `passphrase`), `secret_link.deleted` and `secret_link.settings_changed` are in the audit log, and for requests `secret_request.created`, `secret_request.received` (with the IP address and browser), `secret_request.revealed`, `secret_request.closed` (with why: `time`, `manual`, `saved` or `purged`) and `secret_request.deleted`. The secret is never in it.

### Events

`secret_link.viewed` (`linkId`, `view`, `of`, `viewsLeft`, `portalAccountId`, `link`) is raised each time a link is opened, and `secret_link.burned` (`linkId`, `reason`: `views`, `time`, `manual` or `passphrase`, `link`) when its secret is gone. `secret_request.created` (`requestId`, `label`, `createdById`, `contactId`, `ticketId`, `vaultItemId`, `allowFile`, `expiresAt`, `link`) and `secret_request.expired` (`requestId`, `link`, when one ran out unanswered) are raised for requests. None of them has the secret or the link's token.

`secret_request.answered` is raised when a client answers a request, for [workflows](workflows.md) to start on. It says only that an answer came: `requestId`, `label`, `createdById` (who asked), `contactId`, `ticketId`, `hasFile`, `portalAccountId` and `link`. The answer is never in it, and no workflow step can reveal it or save it to the vault: only a person can, from the request.

### API

| Method and path | What it does |
| --- | --- |
| `GET /api/v1/secret-links` | Your links (`?mine`, `?live`, `?orgId`, `?ticketId`), and everyone's where you have `secret_link:manage`. |
| `POST /api/v1/secret-links` | Makes a link from a payload the caller encrypted. Returns the URL without its key. |
| `GET /api/v1/secret-links/{id}` | A link and the tries at opening it. |
| `POST /api/v1/secret-links/{id}/expire` | Expires a link and deletes its secret. |
| `DELETE /api/v1/secret-links/{id}` | Deletes a link. |
| `GET`, `PUT /api/v1/secret-links/settings` | The defaults and limits. |
| `GET /api/portal/v1/secret-links/{token}` | What the link's page shows (no view used). |
| `POST /api/portal/v1/secret-links/{token}/open` | Uses a view and returns the ciphertext. |
| `GET /api/v1/secret-requests` | Your requests (`?mine`, `?orgId`, `?ticketId`, `?vaultItemId`), and everyone's where you have `secret_link:manage`. |
| `POST /api/v1/secret-requests` | Makes a request. Returns its URL, once. |
| `GET /api/v1/secret-requests/{id}` | A request (never what was sent). |
| `POST /api/v1/secret-requests/{id}/reveal` | What the client sent. |
| `POST /api/v1/secret-requests/{id}/save` | Saves what was sent to the vault (text as the item's secret, a file as its file), and ends the request. `409` until you've revealed it yourself (`revealedByYou` on the request), and once the request has ended (its answer is deleted then). |
| `POST /api/v1/secret-requests/{id}/close` | Ends a request and deletes anything sent. |
| `DELETE /api/v1/secret-requests/{id}` | Deletes a request. |
| `GET /api/portal/v1/secret-requests/{token}` | What the request's page shows, with its public key. |
| `POST /api/portal/v1/secret-requests/{token}` | Answers it, encrypted to its key (`{ephemeralKey, payload, hasFile}`). |

The payload format is in [ADR-148](adr/0148-secret-links.md#encryption-the-key-lives-only-in-the-link).

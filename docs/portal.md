# Client portal

The **client portal** (the `portal` module) is a separate site where your clients' contacts sign in to see and raise their support requests. It runs as its own app (`portal`, at `HUXLEY_PORTAL_DOMAIN` in the compose stack) with its own sign-in, sessions and API, kept apart from staff accounts (ADR-040).

Contacts can sign in, see their tickets, raise new ones and reply, in your branding. The service catalog, help articles, devices and approvals follow, along with your clients' own sign-in providers.

## Setting it up

1. Turn on **Client portal** under **Settings → Modules**. The service desk preset has it on.
2. Make sure **email** works (**Settings → Email**; see [Email](operations.md#email)), since sign-in links go by email.
3. Tell the API where the portal is with `HUXLEY_HTTP__PORTAL_PUBLIC_URL`, for example `https://support.example.com`. The compose stack sets it from `HUXLEY_PORTAL_DOMAIN`. Without it, links aren't emailed.

## Branding and domains

The portal wears your brand. Set it under **Settings → Organizations → (your MSP) → Settings → Branding**:

- **Brand name:** shown on the sign-in page, in the sidebar and in page titles. It defaults to the organization's name.
- **Portal theme:** the portal's colours (light and dark), font and corners, edited with a preview and contrast check. Set just an accent for buttons, links and highlights, and text on it switches between white and near-black to stay readable. See [Themes](theming.md).
- **Logo:** a PNG, JPEG, WebP or SVG up to 200 KB, shown on the sign-in page and in the sidebar.
- **Support email:** where contacts are told to write.

Like every setting, these apply to the organization and everything below it, so **a client can have its own branding** by setting any of them on the client. Lock a setting at the MSP to stop clients changing it.

These are the portal's only. Your team's own app is branded separately, under **Platform branding** on the top organization's settings:

- **Platform name:** replaces "Huxley" in browser tab titles and on the staff sign-in page.
- **Staff sign-in logo:** a PNG, JPEG, WebP or SVG up to 200 KB, shown on the staff sign-in pages instead of the Huxley robot.
- **Favicon:** a square PNG, SVG or ICO up to 32 KB, the browser tab icon instead of the Huxley robot.
- **Staff theme:** the staff app's colours, font and corners. See [Themes](theming.md).

They can only be set on the top organization, and anyone can read them before signing in (`GET /api/v1/auth/branding`), as the sign-in page needs them.

**Which branding shows:**
- Before signing in, the portal shows the branding of the organization whose **portal domain** matches the address it's opened at. Without a match, it shows your MSP's.
- After signing in, it shows the branding of the contact's company, with the client's own settings over the MSP's.

**Portal domain:**
- Each organization can have its own portal address, such as `support.contoso.com`, and a domain belongs to one organization only.
- Sign-in links for its contacts, and those of organizations below it, use that address. Without one, they use `HUXLEY_HTTP__PORTAL_PUBLIC_URL`.
- Point the domain's DNS at your server. The compose stack's Caddy serves `HUXLEY_PORTAL_DOMAIN` with its own certificate, so add a site block for each extra domain, reverse-proxied to `portal:3000` like the first.

## Giving contacts access

- **Inviting:** on a contact's page, under **Portal access**, choose a **portal role** and press **Invite to the Portal**. They get an email with a sign-in link. The contact needs an email address, and each address can have portal access only once.
- **Statuses:** a contact shows as **Invited** until they first sign in, then **Active**.
- **Other changes:** you can change their role, **email a new sign-in link**, or **disable** portal access. Disabling ends their sessions at once, and **Re-enable** gives access back.
- **Who can:** seeing who has access needs `crm:read` at the client. Inviting and changing access needs `crm:manage`.
- **Records:** changes are audited (`portal.account_invited`, `portal.account_updated`).

## People

Client admins manage their own organization's portal access under **People**: no ticket to the service desk needed.

- **The list** shows their company's contacts, and who can sign in (invited, has access, or no longer has access).
- **Add someone** creates a contact at their company and, if they ask, gives them access with a role. An invitation is emailed.
- **Give Access** to a colleague who's already a contact, or **change** what they can do. **Remove Access** signs them out everywhere. **Restore Access** brings it back.
- **Limits:** only their own company's contacts, and never their own access (another admin, or the service desk, changes that). Staff see and change the same accounts on the contact's page.

## Portal roles

| Role | What they can do |
|---|---|
| **Client user** | Their own tickets: see, raise, reply. The service catalog and help articles. |
| **Client approver** | As a client user, and approve what's sent to them. They also see the company's projects, quotes, invoices and compliance programs, and sign off a program's responsibility matrix. |
| **Client admin** | As a client approver, and also every ticket of their company, its devices (and which have the Huxley agent), and their colleagues' portal access. |

## Tickets

- **Seeing tickets:** contacts see the tickets they asked for. **Client admins** can switch to **all of their company's** tickets.
- **The conversation:** a ticket shows its status, its details, and the public conversation: your public notes and the resolution. **Internal notes, assignees, time, queues and SLA details never reach the portal.**
- **Raising a ticket:** a ticket raised in the portal belongs to the contact's company, with the contact as requester and its source set to `portal`. It gets the default type, routing and SLA, and whatever workflows act on new tickets.
- **Replying:** a reply is a public note by the contact. Replying to a resolved ticket reopens it. Closed tickets can't be replied to, so the contact raises a new one.
- **Notifications:** with the **Service desk notifications** pack (1.1.0), whoever a ticket is assigned to is told when the requester replies in the portal, as they are for email replies.
- **The service desk module** must be on for the company.

## Announcements

Your staff can send announcements to all clients or chosen ones (ADR-135, [Sending notifications](accounts.md#sending-notifications)). Unread ones show as a banner at the top of every portal page, coloured by severity, until the contact reads or dismisses it, or it ends. **Notifications** (the bell in the top bar, with the unread count) lists them all. When it's also emailed, active contacts get an email linking to it in the portal.

**Email settings.** Contacts choose what the portal emails them under **Profile → Notification Settings**: turning **Announcements** off stops announcement emails but not the banner or the bell. **Critical** announcements are emailed regardless. Every announcement email ends with an **Unsubscribe** link that works without signing in: it opens a page for that contact and that kind of email only, where a button turns it off (or back on); opening the link changes nothing, because email security scanners open links too. The link lapses after 180 days. Mail apps' own unsubscribe button (the `List-Unsubscribe` header) turns it off in one click.

## Signing in

- **A sign-in link**, emailed when they enter their address. It works once, for 15 minutes. Opening the link shows a **Sign In** button rather than signing in straight away, because email security scanners open links too.
- **Their organization's account**, when the client has a sign-in provider (below). They enter their email, and the portal sends them to their company's sign-in page and back.
- **A password**, once they've set one in the portal. Five wrong passwords in a row lock the account for a minute. The wait doubles with each further miss, up to about an hour.
- **Not revealing accounts:** asking for a link answers the same whether or not the address has access, so nobody can find out who your clients are.
- **Sessions** last up to 14 days, ending after a day unused.
- **Separation:** the portal has its own session cookie (`hx_portal_session`) and its own API (`/api/portal/v1`). A portal session can't reach the staff API, and a staff session can't reach the portal's.

## Requests

**Request Something** in the portal lists the forms you offer there. Contacts fill one in, and its workflows run, the same as when staff fill it in.

- **Offering a form:** in the form's editor, tick **Offer in the client portal**. Optionally give a **Portal category**, such as *Accounts* or *Hardware*, to group forms. A form is offered to contacts of its organization and of the organizations below it, so an MSP's form reaches every client.
- **What the workflows get:** the answers as inputs, and `trigger.context` with `client` (the contact's company), `contact` (name, email, phone…) and `portal` (their portal account and role). The runs happen for the contact's company.
- **Who the runs act as:** each workflow's run-as service account, as for a public link. They never act as a person.
- **No lookups:** forms that look choices up through an integration can't be offered in the portal.
- **Following up:** contacts see **Your requests** with a status: *Received* (no workflow to run), *In progress*, *Done*, or *Being looked at* (a run failed or was cancelled; check the run history).

## Help articles

**Help Articles** in the portal shows knowledge base articles meant for clients: published, with the visibility **Clients** or **Public**. Contacts see those of their company and of the organizations above it, so an MSP's articles reach every client, and a client's own documentation reaches only that client.

- **Only the published revision** shows. Drafts, reviews and history stay with staff.
- **Search** matches titles and text, best match first, and categories with articles are listed for browsing.
- **The knowledge module** must be on for the company. The portal's navigation shows only the parts that are on (tickets, help articles).

## Devices

**Devices** in the portal lists the company's assets in use (not retired or disposed), from the CMDB.

- **Client admins** see all of their company's devices. **Everyone else** sees the devices assigned to them.
- **Shown:** name, type, serial number, hostname, make and model, site, who it's assigned to, and the warranty end date. Notes, custom fields, outside ids and sync details stay with staff.
- **Raise a ticket about it:** from a device's page. The new ticket is linked to the device, so staff see it on the ticket's Assets card.
- **The CMDB module** must be on for the company.

## Huxley agent

When the [Huxley agent](./agents.md) is on, **client admins** get a **Huxley Agent** page:
- Which of their company's devices have the agent, each one's status, version and last check-in.
- Each device's **capability ceiling**: inventory only (no code can run), approved scripts, or approved and one-off scripts. The ceiling is set on the device: their provider can lower it, but can't raise it.
- The SHA-384 fingerprints of the CA the agent pins. On any device, `huxley-agent status` prints the pinned CA, so a client can check it out of band.

- **Every script run on their devices:** who approved it, how it went, and the first lines of output. A CSV export is available for audits.
- Their provider's **signing root**: how it's kept, and its fingerprint.
- **What the agent may do here:** admins can lower it to inventory only or approved scripts only, and turn off one-off scripts. Huxley stops sending scripts at once, and the devices enforce it once the provider signs its next policy.

- **Co-approval:** admins can require their own approvers' approvals as well as the provider's (0 to 5). Client approvers and admins enrol with a passkey and approve the provider's approved scripts for their devices, on the same page. One-off (ad-hoc) runs on their devices wait there too, with the full script shown, and each approval covers that one run.

## Approvals

Workflow **approval** steps can ask client contacts, who decide in the portal's **Approvals** page.

- **In the step's `approvers`:**
  - `contact:<id>` names a contact. They need portal access at the run's company, as a client approver or client admin.
  - `client_approvers` means all of the run's company's client approvers and client admins.
  - Mix them with staff (`user:`, `team:`, `role:`) freely. The first decision counts.
- **Telling them:** they're emailed a link to the approval in the portal, at their company's portal domain or `HUXLEY_HTTP__PORTAL_PUBLIC_URL`, when email is set up. The portal's home page shows what's waiting.
- **The decision** is the step's output, as for staff. `by` has the contact's `id`, `name` and `email`, plus `contact` and `portal_account`.
- **The run's company** decides who `client_approvers` is, so run the workflow for the client: a form submitted for it, a trigger at it, or a workflow saved there.

## Reports

**Reports** in the portal shows the dashboards you publish there, to client admins, with their own company's numbers.

- **Publishing:** in a shared dashboard's designer, choose **Show in the Client Portal**. A personal dashboard can be shared first (needs `dashboard:manage`). It shows in the portal of its organization and the organizations below it, so a dashboard at the MSP reaches every client. Every widget on it must be one the portal may show: a library widget marked **May show in the client portal**, or a one-off widget over tickets, time entries or assets (ADR-134).
- **Their numbers only:** every widget is narrowed to the contact's company, whatever organization its query names. Only tickets, time entries and assets show there, and only where those modules are on for the company; anything else shows as unavailable. The portal gets each widget's numbers (and a code visual's drawing), never the queries behind them.
- **Range:** they can pick a range. The dashboard's own range is the default.
- **Home page widgets:** client admins also see the widgets placed on the portal's home page (Analytics: [Widgets on other pages](analytics.md#widgets-on-other-pages)): library widgets published for the portal, with their company's numbers.

## Compliance

**Compliance** in the portal shows client approvers and admins their company's active compliance programs, with each framework's score, when the `grc` module is on (see [Compliance](./compliance.md)). **Who Does What** shows the program's shared responsibility matrix: each control, whose responsibility it is, and how far along it is.

When you ask them to sign off the matrix, they see **Your sign-off is needed**. They sign by typing their full name and agreeing.

When you ask a contact to accept a risk, they see it under **Risks for you to decide**, with your description of it and when the acceptance would lapse. They accept it by typing their full name, or decline it. Risks they've accepted are listed below.

When you ask the company for evidence, it shows at the top of **Compliance** as **Evidence you're asked for**: the contact you named sees it, or every approver and admin when you named nobody. They answer with a file, a note, or both, and you review it before it counts.

## Technology plan

**Technology Plan** shows approvers and admins their company's roadmap and the recommendations their advisor has proposed, when the `advisory` module is on. They approve, put off or decline each one, with a note. See [Advisory](./advisory.md#plans-recommendations-initiatives-and-the-roadmap).

## Business reviews

**Business Reviews** shows approvers and admins the reviews their advisor has delivered, with the summary, each section and the agreed action items, and a PDF. Staff talking points and notes aren't shown. See [Advisory](./advisory.md#business-reviews-qbr-ebr-and-security-reviews).

## Policies

**Policies** shows every portal user (any role) the policies they've been asked to read, when the `grc` module is on. They read each one and record that they have with their name. See [Compliance](./compliance.md#policies).

## Two-factor sign-in

Signing in with a link or password always needs a second step (ADR-124). Contacts choose a **passkey** (their fingerprint, face, device PIN or a security key) or an **authenticator app** (Microsoft Authenticator, Google Authenticator, 1Password and others), or both: **Profile**, **Manage Two-Factor Sign-In**.

- **The first sign-in** goes straight to that page. Nothing else in the portal works until one is set up.
- **Recovery codes:** ten, shown once with the first second step. Each signs in once without the device. They can replace them from the same page.
- **Passkeys** are bound to the portal's address (`HUXLEY_HTTP__PORTAL_PUBLIC_URL`), so they need it set.
- **Signing in with their organization's account** isn't asked for a second step: their organization's sign-in decides that.
- **A lost device:** on the contact's page, **Reset Two-Factor Sign-In**. It removes their passkeys and app, their sessions end, and they set one up again at their next sign-in.
- **Wrong codes** count toward the same lockout as wrong passwords. A sign-in allows five tries within five minutes.
- **The last second step** can't be removed: add another first. Removing the app needs a current code.

## Signing in with their organization

Contacts can sign in with their company's own accounts, such as the client's Microsoft Entra tenant. Add it on the client's page, **Portal** tab, **Add a Provider** (needs `crm:manage`).

- **Microsoft Entra ID:** register an app in the client's tenant with the redirect URI `https://<portal address>/auth/sso/callback` (the client's portal domain, or `HUXLEY_HTTP__PORTAL_PUBLIC_URL`), and create a client secret. Enter the tenant ID, client ID and secret. Any other OpenID Connect provider works with its issuer URL.
- **Email domains:** the addresses it signs in, e.g. `contoso.com`. A domain belongs to one provider. When someone enters an address at that domain, the portal goes to their organization's sign-in page instead of emailing a link.
- **Who gets in:** contacts who already have portal access, at the client or an organization below it. Turn on **Give portal access to contacts with a matching address** to give contacts an account, with the role you choose, the first time they sign in. Nobody without a contact record gets in.
- **The link to their account** is kept after the first sign-in, so a later change of address doesn't lock them out.
- **The client secret** is encrypted with the client's key and is never shown again.
- **Safety:** the sign-in is bound to the browser that started it (a cookie), works once within 10 minutes, and only ever returns to this portal's callback page. ID tokens are verified (signature, issuer, audience, expiry, nonce), with PKCE.

## API

- Staff:
  - `GET /api/v1/orgs/{id}/portal-accounts`
  - `POST /api/v1/contacts/{id}/portal-access` with `{ role }`
  - `GET`/`POST /api/v1/orgs/{id}/portal-identity-providers`; `PUT`/`DELETE /api/v1/portal-identity-providers/{id}`
  - `POST /api/v1/portal-accounts/{id}/mfa-reset`
  - `PATCH /api/v1/portal-accounts/{id}` with `{ role, status, version }`
  - `POST /api/v1/portal-accounts/{id}/invitation` (a new sign-in link)
- The portal's own API, with portal sessions only:
  - `POST /api/portal/v1/auth/link`, `…/auth/redeem`, `…/auth/password`, `…/auth/logout`
  - `POST /api/portal/v1/auth/sso/start` with `{ email, redirect }` (404 when no provider has the domain); `POST …/auth/sso/callback` with `{ state, code }`
  - `GET /api/portal/v1/branding?host=` (before signing in; also in `/me` after)
  - `GET /api/portal/v1/me`
  - `GET`, `POST /api/portal/v1/tickets` (`status=open|closed`, `scope=mine|company`, `q`); `GET …/tickets/{id}`; `POST …/tickets/{id}/replies`
  - `PUT /api/portal/v1/me/password`
  - `GET /api/portal/v1/articles` (`q`, `category`), `GET …/articles/{id}`
  - `GET`/`POST /api/portal/v1/people`; `POST`/`PATCH …/people/{contact}/access` (client admins)
  - `GET /api/portal/v1/dashboards`, `GET …/dashboards/{id}?range=` (client admins)
  - `GET /api/portal/v1/approvals`, `GET …/approvals/{id}`, `POST …/approvals/{id}/decision` `{ approve, comment }`
  - `GET /api/portal/v1/devices` (`q`), `GET …/devices/{id}`; `POST …/tickets` takes an optional `assetId`
  - `GET /api/portal/v1/catalog`, `GET …/catalog/{id}`, `POST …/catalog/{id}/requests` `{ answers }`; `GET …/requests`
  - Two-factor: `…/auth/link` redemption and `…/auth/password` answer `202 { challenge }` when a code is needed; finish with `POST …/auth/mfa` `{ challenge, code }`. `GET …/me/mfa`; `POST …/me/mfa/totp` (start), `…/totp/confirm` `{ code }` (returns recovery codes), `…/totp/disable` `{ code }`, `…/recovery-codes`

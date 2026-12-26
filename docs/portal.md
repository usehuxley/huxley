# Client portal

The client portal is a separate website where your clients' staff sign in to raise and follow their support tickets. Depending on their role, they can also approve requests, accept quotes, see invoices and projects, and read help articles. It shows your branding, not Huxley's, and it's kept apart from your own staff's Huxley.

This page has two parts:

- **[Setting up the portal](#setting-up-the-portal)** is for your team: the administrators and account managers who turn the portal on, brand it, and give client contacts access.
- **[Using the portal](#using-the-portal)** is written for your clients' staff. You can send them a link to it.

## Setting up the portal

**Who this is for:** administrators who set up the portal, and account managers or service desk staff who give contacts access.

**Before you start:**

- The **Client portal** module must be on (**Settings → Modules**). It needs **Clients and contacts**. For tickets in the portal, the **Service desk** must be on too.
- Huxley must be able to send email (**Settings → Email**), because sign-in links go by email.
- Whoever runs your Huxley server sets the portal's address, `HUXLEY_HTTP__PORTAL_PUBLIC_URL` (for example `https://support.example.com`). The Docker Compose stack sets it from `HUXLEY_PORTAL_DOMAIN`. Without it, no sign-in links are emailed. See [Configuration](configuration.md).
- To see who has portal access you need permission to view companies (`crm:read`) at the client. To invite contacts, change their access and add sign-in providers you need permission to manage companies (`crm:manage`).
- To change branding you need permission to manage organization settings (`org:settings:manage`).

### Brand the portal

The portal shows your brand name, logo and colours. Set them once at your MSP, and every client's portal uses them.

1. Go to **Settings → Organizations** and open your MSP.
2. Under **Organization Settings**, find the **Branding** settings:
   - **Brand name:** shown on the sign-in page, in the portal's menu and in browser tab titles. It defaults to the organization's name.
   - **Logo:** a PNG, JPEG, WebP or SVG up to 200 KB, shown on the sign-in page and in the menu.
   - **Support email:** where contacts are told to write.
   - **Portal theme:** the portal's colours (light and dark), font and corners, with a preview and contrast check. Setting just an accent colour is enough. See [Themes and branding](theming.md).
   - **Portal domain:** the portal's address for this organization (below).
3. Save each setting.

Settings apply to the organization and everything below it. **A client can have its own branding:** open the client under **Settings → Organizations** and set any of these there. To stop clients changing a setting, lock it at your MSP.

**Which branding shows:** before signing in, the portal uses the organization whose **Portal domain** matches the address it was opened at, or your MSP's if none matches. After signing in, it uses the contact's company, with the client's own settings over your MSP's.

::: tip
These settings brand the client portal only. Your own staff's Huxley is branded separately, under **Platform branding** on your top organization: see [Themes and branding](theming.md).
:::

<Screenshot alt="Settings → Organizations → the MSP organization, Organization settings card with the Branding group open: Brand name, Logo with an uploaded logo, Support email, Portal theme and Portal domain" />

### Give a client its own portal address

Each organization can have its own portal address, such as `support.contoso.com`.

1. Set **Portal domain** in the client's **Branding** settings. A domain can belong to only one organization.
2. Point the domain's DNS at your Huxley server, and have whoever runs it serve that domain. In the Compose stack, add a Caddy site block for the domain that reverse-proxies to `portal:3000`, like the existing one.

Sign-in links for that client's contacts (and those of organizations below it) then use the client's address.

### Portal roles

Each contact with access has one portal role:

| Role                | What they can do                                                                                                                                                                                                                                                                            |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Client user**     | See, raise and reply to their own tickets. Use **Request Something** and **Help Articles**, see their own **Devices**, read **Policies** they're asked to, accept or decline **Quotes** sent to them, and browse the **Storefront** (and request quotes from it, unless you turn that off). |
| **Client approver** | Everything a client user can, plus decide **Approvals** sent to them, request quotes from the **Storefront**, and see the company's **Projects**, **Quotes**, storefront requests, **Invoices**, **Compliance**, **Technology Plan** and **Business Reviews**.                              |
| **Client admin**    | Everything a client approver can, plus see every ticket of their company and all its devices, manage their colleagues' access under **People**, see **Reports**, and manage the **Huxley Agent** for their devices.                                                                         |

A page only appears when its module is on for the company: for example, **Quotes** needs Sales and quoting, and **Invoices** needs Invoicing. A client user sees **Quotes** once a quote is sent to them, and sees only those quotes.

### Invite a contact

1. Open the contact (from the client's **Contacts** tab).
2. In the **Portal Access** card, choose a **Portal role**.
3. Click **Invite to the Portal**.

They're emailed a sign-in link. The contact needs an email address, and each address can have portal access only once. The contact shows as **Invited** until they first sign in, then **Active**.

From the same card you can:

- change their role and click **Save Role**;
- **Email a New Sign-In Link**;
- **Reset Two-Factor Sign-In**, when they've lost their phone or security key. Their passkeys and authenticator app are removed, their sessions end, and they set up a new one at their next sign-in;
- **Disable Portal Access**, which ends their sessions at once. **Re-enable** gives access back.

The client's **Portal** tab lists everyone at the client who has portal access.

<Screenshot alt="A contact's page with the Portal access card: status Active, the Portal role set to Client approver, and the Save Role, Email a New Sign-In Link, Reset Two-Factor Sign-In and Disable Portal Access buttons" />

Client admins can also give their own colleagues access from the portal's **People** page, without asking you.

### See the portal as a contact

To check what a contact sees, click **Open Portal As Them** in their **Portal Access** card. You need `portal:impersonate` at their company (owners have it), and their access must be **Active**. Enter a reason (it goes in the audit log), click **Continue With Passkey** and confirm with your passkey. The portal opens in a new tab (if your browser blocks it, use the link shown; it works once, for 2 minutes): press **Open the Portal**.

You see the portal as they do, **read-only**: nothing can be raised, replied to, approved, accepted, paid or signed as them. A banner at the bottom says whom you're viewing as; **End** (or **Sign Out**) finishes. It also ends after 30 minutes (by default), when you sign out of Huxley, or when you lose `portal:impersonate` there. The start, the portal opening and the end are in the audit log as yours, on their behalf, at the client's organization. The contact isn't emailed.

### Let a client sign in with its own accounts

Contacts can sign in with their company's own accounts, such as the client's Microsoft Entra ID (Azure AD) tenant, instead of emailed links.

1. In the client's directory, register an app with the redirect URI `https://<portal address>/auth/sso/callback` (the client's portal domain, or your main portal address), and create a client secret.
2. In Huxley, open the client, go to its **Portal** tab, and under **Sign-In With Their Organization** click **Add a Provider**.
3. Choose the **Kind** and fill in the **Provider name** (shown to contacts), and the **Tenant ID**, **Client ID** and **Client secret**. For another OpenID Connect provider, give its **Issuer URL** instead of a tenant.
4. Enter the **Email domains** it signs in, separated by commas, such as `contoso.com`. A domain can belong to only one provider.
5. To let contacts in without inviting each one, tick **Give portal access to contacts with a matching address** and choose **Their role**.
6. Click **Save**.

When someone enters an address at that domain, the portal sends them to their company's sign-in page instead of emailing a link. Only people who already exist as contacts get in. Their company's sign-in decides whether they need a second step, so the portal doesn't ask for one.

### Tickets in the portal

- Contacts see the tickets they raised. Client admins can switch to all of their company's tickets.
- A ticket shows its status, its details, and the public conversation: your replies and the resolution. **Internal notes, assignees, time, queues and SLA details never reach the portal.**
- A ticket raised in the portal belongs to the contact's company, with the contact as requester and **Portal** as where it came from. It gets the default type, routing and SLA, and whatever workflows act on new tickets.
- A contact's reply is a public note. Replying to a resolved ticket reopens it. Closed tickets can't be replied to.
- With the built-in **Service desk notifications** pack, a ticket's assignee is told when the requester replies in the portal. See [Service desk](servicedesk.md).

### Requests

**Request Something** in the portal lists the forms you offer there. When a contact fills one in, its workflows run, the same as when your staff fill it in. Use it for things like new starters, software requests or hardware orders.

**To offer a form in the portal:**

1. Open the form's editor (**Engine → Forms**).
2. Tick **Offer in the client portal**.
3. Optionally, give a **Portal category**, such as _Accounts_ or _Hardware_, to group forms.
4. Publish the form.

A form is offered to contacts of its organization and of the organizations below it, so a form at your MSP reaches every client. Forms that look up choices through an integration can't be offered in the portal.

Contacts follow their requests under **Your Requests**, with a status: **Received** (no workflow to run), **In Progress**, **Done**, or **Being looked at** (a run failed or was cancelled: check the run history). See [Forms](forms.md).

### Approvals

Workflow approval steps can ask client contacts, who decide on the portal's **Approvals** page. For example, the **Change approvals** pack asks the client to approve high-risk changes, and the **Project scope approvals** pack asks them to approve scope changes.

- In the step's `approvers`, `contact:<id>` names one contact, who needs portal access at the run's company as a client approver or client admin. `client_approvers` means all of the company's client approvers and client admins. You can mix them with staff approvers; the first decision counts.
- They're emailed a link to the approval when email is set up, and the portal's home page shows what's waiting.
- They can **Approve**, **Reject** or **Ask for Changes**, with an optional comment.
- Run the workflow for the client (a form submitted for it, a trigger at it, or a workflow saved there), so `client_approvers` means that client's people.

See [Workflows](workflows.md) for approval steps.

### Reports

**Reports** in the portal shows client admins the dashboards you publish there, with their own company's numbers.

1. Open a shared dashboard's designer and choose **Show in the Client Portal**.
2. Every widget on it must be one the portal may show: a library widget marked **May show in the client portal**, or a one-off widget over tickets, time entries or assets.

A dashboard shows in the portal of its organization and those below it. Every widget is narrowed to the contact's company, whatever its query says, and the portal gets only the numbers, never the queries. Client admins can pick a range; the dashboard's own range is the default. Widgets published for the portal can also go on the portal's home page: in **Settings → Organizations**, open the organization and click **Edit Portal Home Widgets** in the **Portal Home Page** card (you need `dashboard:manage`). See [Reports](reports.md) and [Reporting data](analytics.md).

### Other pages in the portal

Each of these appears only when its module is on for the client:

- **Help Articles:** published [knowledge base](knowledge.md) articles with the visibility **Clients**, from the contact's company and the organizations above it. Only the published version shows.
- **Devices:** the company's [assets](assets.md) in use. Client admins see all of them; everyone else sees the devices assigned to them. Notes, custom fields and sync details stay with your staff. A contact can **Raise a Ticket About It** from a device, and the ticket is linked to the device.
- **Sites:** the company's sites (with the clients and contacts module): names, addresses and phone numbers, on a map when [maps](crm.md#site-maps) are on, with a **Directions** link for each located site. Every role sees this. Custom fields and opening hours stay with your staff.
- **Projects:** see [Projects](projects.md#what-the-client-sees).
- **Quotes:** quotes you send, which contacts accept by signing, or decline. See [Sales and quoting](sales.md).
- **Storefront:** products and services the client can ask you to quote, by category, with estimated prices if you show them. Each request becomes an opportunity. It shows to the clients you offer it to. See [Offer a storefront in the portal](sales.md#storefront).
- **Invoices:** the company's invoices, with a PDF of each and, where your accounting system gives one, a **Pay** link. See [Invoicing](billing.md).
- **Compliance:** the company's compliance programs, the shared responsibility matrix (**Who Does What**) for them to sign off, risks for them to accept, and evidence you've asked for. See [Compliance](compliance.md).
- **Policies:** policies a contact has been asked to read and acknowledge. Every role sees this.
- **Documents to Sign:** documents sent to the contact for signature, and ones they've signed. See [Document signing](signing.md).
- **Technology Plan** and **Business Reviews:** the client's roadmap and recommendations to decide on, and the reviews you've delivered. See [Advisory](advisory.md).
- **Huxley Agent** (client admins): which of the company's devices run the [Huxley Agent](agents.md), its relays (read-only), every script run on them, and controls to limit what the agent may do or to require their own approvals as well as yours.

### Announcements

Your staff can send announcements to all clients or chosen ones, for example about planned maintenance (see [Users and access](accounts.md#notifications)). Unread announcements show as a banner at the top of every portal page until the contact reads or dismisses them, or they end. Critical announcements are always emailed.

## Using the portal

This part is for you if your IT provider has given you access to their support portal. Your provider may call it something else, and it shows their name and logo.

What you see depends on the role your provider gave you. If you can't find a page mentioned here, it isn't part of your access: ask your IT provider.

### Sign in

1. Open the portal's address (your IT provider will have sent it).
2. Enter your **Work email** and click **Continue**.
3. Either:
   - **Your company's sign-in page opens** (for example, Microsoft). Sign in there as you usually do, and you're taken back to the portal.
   - **Or a sign-in link is emailed to you.** Open the email and click the link, then click **Sign In**. The link works once, within 15 minutes. If it has expired, click **Get a New Link**.
4. If asked, confirm it's you with your passkey (**Use a Passkey**) or a **Code** from your authenticator app, then click **Sign In**.

**Prefer a password?** Once you've set one (see [Your profile](#your-profile)), click **Sign in with a Password** on the sign-in page, enter your **Work email** and **Password**, and click **Sign In**.

If you type the wrong password or code too many times, you'll have to wait a little before trying again.

<Screenshot alt="The portal sign-in page in an MSP's branding: their logo, the Work email field, the Continue button and the Sign in with a Password link" />

### Set up two-factor sign-in

The first time you sign in with a link or password, the portal asks you to add a second way to prove it's you. You can't use the rest of the portal until you do. Choose one, or both:

- **A passkey:** your fingerprint, face, device PIN or a security key. Give it a **Name** and click **Add a Passkey**, then follow your browser's prompt.
- **An authenticator app,** such as Microsoft Authenticator, Google Authenticator or 1Password. Click **Turn On**, scan the QR code with the app, type the **Code from the app**, and confirm.

The portal then shows ten **recovery codes**. Save them somewhere safe: each one signs you in once if you lose your phone or key. You won't see them again, but you can make a new set with **Replace Recovery Codes**.

To change these later, go to your profile and click **Manage Two-Factor Sign-In**. If you've lost every way in, ask your IT provider to reset your two-factor sign-in.

### Raise a ticket

1. Click **Raise a Ticket** (on **Home** or **Tickets**).
2. In **What do you need?**, write a short summary.
3. In **Details**, say what happened, what you've tried and who's affected.
4. Click **Raise Ticket**.

Your IT provider is told straight away, and you'll get their replies by email and in the portal.

### Follow and reply to your tickets

**Tickets** shows what you've asked for and where it's up to. Switch between **Open** and **Resolved and Closed**, or search by title or reference. If you're a client admin, you can switch between your own tickets and all of your company's.

Open a ticket to see its details and the conversation. To answer, type in **Reply** and click **Send Reply**. Replying to a resolved ticket reopens it. A closed ticket can't be reopened: raise a new one.

When a ticket is resolved, you may be asked how it went. Choose a rating under **Your Rating** on the ticket, or click a rating in the email, add a comment if you like, and click **Send**.

<Screenshot alt="A ticket in the portal: its status and details, the conversation with a reply from the IT provider, the Reply box with the Send Reply button, and the Your rating card" />

### Ask for something

**Request Something** lists the requests your IT provider has set up, such as a new starter or a software install.

1. Click **Request Something** and choose the request.
2. Fill in the form and click **Send Request**.

**Your Requests** shows each one's status: **Received**, **In Progress**, **Done**, or **Being looked at** if something went wrong and your provider is checking it.

### Approve requests

If you're an approver, your IT provider may ask you to approve things, such as a change to your systems or extra project work. You're emailed when something needs you, and **Home** shows what's waiting.

1. Go to **Approvals** and open the request.
2. Add a **Comment (optional)**.
3. Click **Approve**, **Reject** or **Ask for Changes**.

### Ask for a quote from the storefront

1. Go to **Storefront**. Pick a category on the left, or search.
2. Click **Add** on what you need (click an item's name or picture to read more). It goes into **Your Request**, where you can change how many, add a note to each, describe **Something that isn't listed**, and add **Anything we should know?**.
3. Click **Request a Quote**. Your provider gets it and sends you a quote.

**Your Requests** shows what you've asked for and where each one is: **Awaiting Approval**, **Not Approved**, **Requested**, **Quoted** (with a link to the quote), **Accepted**, **Cancelled** or **Closed**. Approvers and admins see the whole company's requests. Prices in the storefront are estimates (your provider may have prices just for your company); the quote has the real ones. If you can't send a request, ask an approver at your company.

Until it's quoted, open a request to **Change Request** (how many, notes, what isn't listed; set a quantity to 0 to remove it) or **Cancel Request**.

If your provider asks for approval, a client user's request waits for an approver at your company, who is emailed. Approvers open it (or find it under **Approvals**) and click **Approve** (it goes to your provider) or **Reject**, with an optional note; the request updates a moment later, and the requester is emailed the decision. Your provider may approve some requests automatically.

### Accept or decline a quote

Anyone a quote is sent to can answer it, whatever their role. Client approvers and admins can also answer the company's other quotes.

1. Go to **Quotes** (or follow the link in the email) and open the quote.
2. Read what's quoted, the scope of work and the terms. If it has options, tick the ones you want.
3. To accept, type **Your full name**, sign in the **Sign here** box, and click **Accept and Sign**. If your provider asks for quotes to be signed as documents, click **Review and Sign** instead: the quote opens as a document to [sign](#sign-a-document), and it's accepted when you click **Finish**.
4. To decline, click **Decline the Quote** and, if you like, tell your provider why under **Anything we should know?**.

### Sign a document

When someone sends you a document to sign, you get an email with a **Review and Sign** button. You don't need a portal account: the link is just for you, so don't forward it. If you have a portal account, the document also shows under **Documents to Sign**: click **Review and Sign** there.

1. If the sender asked for a code, click **Email Me a Code**, then type the six-digit code and click **Verify**.
2. Read the note on electronic records and signatures, and click **I Agree**.
3. Read the document. Click **Download** to keep a copy first if you like.
4. Fill in your fields (they're highlighted): click **Sign Here** to draw or type your signature and click **Adopt**; fill in any text boxes and tick any boxes you're asked to. Dates and your name fill themselves in.
5. Click **Finish**.

When everyone has signed, you're emailed a link to **Download the Signed Copy**, with its certificate of completion. To refuse, click **Decline to Sign** and say why: the sender sees your reason.

To check that a signed copy hasn't changed, open `/verify` on the portal (**Verify a Signed Document**) and choose the PDF. The file stays on your computer: only its fingerprint is checked.

### Open a secret link

Your provider may send you a password as a link to a page on the portal (`/s/…`). It works a limited number of times (often once) and for a limited time, so save what it shows somewhere safe, like a password manager.

1. Open the whole link, including the part after `#`: that's the key, and it never leaves your browser.
2. If you're asked to, sign in to the portal, or type the passphrase the sender gave you another way.
3. Click **Show the Secret**, then **Copy** (or download the file).

When the link is used up or out of time, the page says so and the secret is gone: ask the sender for a new one. See [Secret links](secret-links.md).

### Send a secret your provider asked for

Your provider may ask you for a password or a file with a link to a page on the portal (`/r/…`). The page says what they need.

1. If you're asked to, sign in to the portal first.
2. Type the secret (or choose the file, if they asked for one), then click **Send Securely**. It's encrypted in your browser, so only your provider can read it.

You can answer once, and only until the time shown. After that, ask them for a new link.

### See invoices and projects

- **Invoices** lists your company's invoices and what's left to pay. Download a **PDF** of any invoice, and click **Pay** where it's offered to pay online.
- **Projects** shows the projects your IT provider runs for you: their progress, milestones, any scope changes sent to you, and the latest status report.

### Manage your colleagues' access

If you're a client admin, **People** lists your company's contacts and who can sign in.

- **Add someone:** enter their **First name**, **Last name** and **Work email**, choose their access, and click **Add**. They're emailed an invitation.
- **Give Access** to a colleague who's already listed, or change what they can do and click **Save**.
- **Remove Access** signs them out everywhere. **Restore Access** brings it back.

You can't change your own access: ask another admin, or your IT provider.

### Notifications and email

The bell at the top shows announcements from your IT provider, such as planned maintenance. Click it to see them all, and **Mark All Read** when you're done.

To choose what the portal emails you, go to your profile and click **Manage Notification Settings**. Turning announcements off stops the emails, but they still show in the portal. Critical announcements are always emailed. Every announcement email also has an **Unsubscribe** link.

### Your profile

Click your name at the top of the portal to open **Your Profile**. There you can:

- set a **Password**, so you can sign in without an emailed link (at least 12 characters; type it in **New password** and **Again**, then click **Set Password**);
- **Manage Two-Factor Sign-In**: passkeys, your authenticator app and recovery codes;
- **Manage Notification Settings**: which emails the portal sends you.

**Sign Out** is at the top of every page.

<Video title="Using the client portal" summary="60–90s, from a client's point of view: sign in with an emailed link and a passkey, raise a ticket, read the reply and answer it, approve a request on the Approvals page, and rate a resolved ticket" />

## Technical details

### Sign-in and sessions

- Sign-in links work once, for 15 minutes. Opening the link shows a **Sign In** button rather than signing in straight away, because email security scanners open links too.
- Asking for a link answers the same whether or not the address has access, so nobody can find out who your clients are.
- Five wrong passwords or codes in a row lock the account for a minute, doubling with each further miss up to about an hour. A sign-in allows five code tries within five minutes.
- Sessions last up to 14 days, ending after a day unused.
- Staff viewing the portal as a contact (ADR-144) get a session that lasts only as long as their impersonation, needs no second step of the contact's (their own passkey was checked), accepts only reads, and ends when they sign out of the staff app.
- The portal has its own session cookie (`hx_portal_session`) and its own API (`/api/portal/v1`). A portal session can't reach the staff API, and a staff session can't reach the portal's.
- Signing in with a link or password always needs a second step (passkey or authenticator app). Passkeys are bound to the portal's address, so `HUXLEY_HTTP__PORTAL_PUBLIC_URL` must be set. The last second step can't be removed, and removing the app needs a current code.
- Sign-in through a client's provider is bound to the browser that started it (a cookie), works once within 10 minutes, and only returns to the portal's callback page. ID tokens are verified (signature, issuer, audience, expiry, nonce), with PKCE. The client secret is encrypted with the client's key and never shown again. After the first sign-in, the link to the contact is kept, so a later change of email address doesn't lock them out.

### Requests and approvals in workflows

- A portal request's workflows get the answers as inputs, and `trigger.context` with `client` (the contact's company), `contact` (name, email, phone and more) and `portal` (their portal account and role). The runs happen for the contact's company and act as each workflow's run-as service account, never as a person.
- An approval decided in the portal is the step's output, as for staff. `by` has the contact's `id`, `name` and `email`, plus `contact` and `portal_account`.

### Announcement emails

Every announcement email ends with an **Unsubscribe** link that works without signing in. It opens a page for that contact and that kind of email only, where a button turns it off or back on; opening the link alone changes nothing. The link lapses after 180 days. Mail apps' own unsubscribe button (the `List-Unsubscribe` header) turns it off in one click.

### Audit

Changes to portal access are audited as `portal.account_invited` and `portal.account_updated`.

### Settings keys

`branding.name`, `branding.logo`, `branding.support_email`, `branding.portal_theme` and `portal.domain`.

### API

Staff API (with `crm:read`, or `crm:manage` to change):

- `GET /api/v1/orgs/{id}/portal-accounts`
- `POST /api/v1/contacts/{id}/portal-access` with `{ role }`
- `PATCH /api/v1/portal-accounts/{id}` with `{ role, status, version }`
- `POST /api/v1/portal-accounts/{id}/invitation` (a new sign-in link)
- `POST /api/v1/portal-accounts/{id}/mfa-reset`
- `GET`/`POST /api/v1/orgs/{id}/portal-identity-providers`; `PUT`/`DELETE /api/v1/portal-identity-providers/{id}`

The portal's own API, with portal sessions only:

- Sign-in: `POST /api/portal/v1/auth/link`, `…/auth/redeem`, `…/auth/password`, `…/auth/logout`. Redeeming a link and `…/auth/password` answer `202 { challenge }` when a second step is needed; finish with `POST …/auth/mfa` `{ challenge, code }`.
- Single sign-on: `POST /api/portal/v1/auth/sso/start` with `{ email, redirect }` (`404` when no provider has the domain); `POST …/auth/sso/callback` with `{ state, code }`.
- `GET /api/portal/v1/branding?host=` (before signing in; also in `/me` after)
- `GET /api/portal/v1/me`; `PUT /api/portal/v1/me/password`
- Two-factor: `GET …/me/mfa`; `POST …/me/mfa/totp` (start), `…/totp/confirm` `{ code }` (returns recovery codes), `…/totp/disable` `{ code }`, `…/recovery-codes`
- Tickets: `GET`, `POST /api/portal/v1/tickets` (`status=open|closed`, `scope=mine|company`, `q`; `POST` takes an optional `assetId`); `GET …/tickets/{id}`; `POST …/tickets/{id}/replies`
- `GET /api/portal/v1/articles` (`q`, `category`), `GET …/articles/{id}`
- `GET /api/portal/v1/catalog`, `GET …/catalog/{id}`, `POST …/catalog/{id}/requests` `{ answers }`; `GET …/requests`
- `GET /api/portal/v1/approvals`, `GET …/approvals/{id}`, `POST …/approvals/{id}/decision`
- `GET /api/portal/v1/devices` (`q`), `GET …/devices/{id}`
- Client admins: `GET`/`POST /api/portal/v1/people`; `POST`/`PATCH …/people/{contact}/access`; `GET /api/portal/v1/dashboards`, `GET …/dashboards/{id}?range=`

See the [API reference](https://docs.usehuxley.io/api/reference/) for the rest.

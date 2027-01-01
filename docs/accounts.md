# Users and access

This page shows you how to decide who can sign in to Huxley, how they sign in, and what they can see and change. It covers organizations, users, teams, roles, sign-in security, single sign-on, API tokens, modules and email.

**Who this is for:** Huxley administrators: the people at your MSP who set Huxley up and look after its users. Everyday users only need [Huxley basics](basics.md).

**Before you start:**

- Everything on this page is under **Settings** (the gear at the bottom of the rail). You only see the parts of Settings your roles allow.
- The first user, created when Huxley was installed, has the **Owner** role and can do everything here.

## How access works

Four ideas decide what someone can do in Huxley.

- **Organizations.** Your MSP and each of its clients is an organization, arranged in a tree: your MSP at the top, clients (and any divisions or brands) below it. Everything in Huxley, from a ticket to a workflow, belongs to an organization.
- **Permissions.** A permission allows one kind of action, such as "View tickets" (`ticket:read`) or "Approve invoices" (`billing:approve`). The full list is in the [permission reference](#permission-reference).
- **Roles.** A role is a named set of permissions, such as **Technician**. You give a person a role *at an organization*. Usually it also applies to every organization below it, so a technician with a role at your MSP can work for every client.
- **Teams.** A team is a group of people. A role given to a team applies to all its members, on top of their own roles. Teams are also how work is assigned, for example in the [service desk](servicedesk.md).

Someone with no roles can sign in but sees nothing. What a person sees also depends on which [modules](#turn-modules-on-or-off) are on: a module that's off hides its pages from everyone.

## Organizations

**Settings → Organizations** shows your whole organization tree. Use it to add clients and divisions, rename them, move them, and open each one's settings. Each organization has a badge: **Parent Provider** on the organization at the top (your MSP), **Provider** on your own brands or divisions, and **Client** on customers.

**Before you start:** you need **View organizations** (`org:read`) to see the tree. Adding, renaming, moving and archiving each need their own permission: `org:create`, `org:update`, `org:move` and `org:archive`.

<Screenshot alt="Settings → Organizations: the Organization Tree with the MSP at the top marked Parent Provider, client organizations indented below it with guide lines, a Client badge beside each, and the ⋮ actions menu open on one client showing Open, Open in New Tab, Copy Link, Add Sub-Organization…, Rename…, Move… and Archive…" />

### Find an organization

- Type in **Search organizations** to filter the tree. Matching names are highlighted, with the organizations above them kept so you can see where they sit. **Clear Search** shows everything again.
- Click the arrow beside an organization to open or close its branch, or use **Expand All** and **Collapse All**.
- **Show Archived** includes archived organizations, crossed out.
- You can also move through the tree with the arrow keys.

### Add a client or division

1. Go to **Settings → Organizations**.
2. Open the **⋮** menu on the organization it goes under (your MSP, for a new client) and choose **Add Sub-Organization…**.
3. Type its **Name** and choose its **Type**: **Client** for a customer, or **Provider** for one of your own brands or divisions.
4. Click **Create**.

You can also add a client from **Clients → Clients** with **Add Client**, which creates the same organization. See [Clients and contacts](crm.md).

### Rename, move or archive an organization

Open the organization's **⋮** menu, then:

- **Rename…**: type the new **Name** and click **Save**.
- **Move…**: choose its **New Parent** and click **Save**. Its sub-organizations move with it, and so does access: people with roles above the new parent can now reach it.
- **Archive…**: hides it from day-to-day use but keeps its history. It must have no active sub-organizations. The top organization can't be archived.

### An organization's own page

Click an organization's name to open its page. Depending on your permissions and modules, it has:

- **Attachments**: contracts, diagrams and other files for the organization.
- **Organization Settings**: its time zone, client portal branding, numbering and other settings, grouped by topic. A value set here applies to this organization and every one below it, unless they set their own. Tick **Lock** before you **Save** to stop organizations below changing it. **Inherit** removes this organization's own value so it uses the one above again. On the top organization, the **Platform branding** group holds your staff sign-in logo, favicon, platform name and staff theme: see [Themes and branding](theming.md).
- **Workflow Variables**: values and secrets that workflows read here and below.
- **Modules**: turn off modules this part of the tree doesn't use (see [Modules](#turn-modules-on-or-off)).
- **SLA Policy**: the service desk targets for tickets here and below.
- **Custom Fields**: values for the fields your administrators defined for organizations.

Changing settings needs **Change organization settings** (`org:settings:manage`) on that organization.

### Custom fields and tags

**Settings → Fields** (`custom_field:manage`) is where you define your own fields for organizations: typed, optionally required, and optionally limited to one client's part of the tree. Click **New Field**, give it a **Field label** and a **Type** (choices need their **Options**, one per line), and click **Add Field**. **Archive** hides a field without losing its values; **Restore** brings it back. **Settings → Tags** (`tag:manage`) is where you create and delete tags: shared labels you can put on records.

## Users

**Settings → Users** lists everyone who can sign in, with their **Status** and **Last sign-in**.

**Before you start:** **View users** (`user:read`) to see the list, **Create users** (`user:create`) to add people, and **Edit users** (`user:update`) to change or disable them. To give roles, you need **Grant and remove roles** (`role_assignment:manage`) at the organization.

### Add a user

1. Go to **Settings → Users** and click **Add User**.
2. Type their **Name** and **Email**.
3. Choose how they get a password:
   - Tick **Email them an invitation to choose their own password** (shown when [email](#set-up-email) is set up). They get a link to choose their own.
   - Or type a **Password** for them (at least 12 characters), or leave it blank and Huxley makes a temporary one. A generated password is shown only once, so pass it on straight away.
4. Click **Create User**.
5. [Give them a role](#give-someone-a-role). Until you do, they can sign in but see nothing.

At their first sign-in, Huxley makes them add a passkey (see [Signing in](#signing-in)).

If you use [single sign-on](#set-up-single-sign-on), you don't need to add people by hand: Huxley can create their account the first time they sign in, or your identity provider can create it ahead of time with [SCIM](scim.md).

### Give someone a role

1. Go to **Settings → Users** and click the person.
2. Under **Roles**, choose a **Role** and the **Organization** where it applies.
3. Leave **Also applies to sub-organizations** ticked for the usual case. Untick it to limit the role to that one organization.
4. Click **Assign**.

To take a role away, click **Remove** beside it.

<Screenshot alt="A user's page in Settings → Users: the Roles card listing 'Technician at Acme MSP and its sub-organizations', with the Role and Organization pickers, the 'Also applies to sub-organizations' checkbox and the Assign button below" />

::: tip You can't give more than you have
To grant or remove a role, you need every permission that role carries, at that organization. So someone allowed to assign roles can't hand out more access than they hold themselves. Owners are the exception: they can grant any role, and only owners can grant **Owner**.
:::

### Check what someone can do

On a user's page, **Effective Permissions** shows what they can do at one organization and which role gives each permission:

1. Choose the organization under **At organization**.
2. Click **Show**.

This includes roles they get through teams.

### Change or disable a user

On the user's page:

- **Edit Name** corrects their name. If single sign-on or SCIM manages them, their identity provider may set it back.
- **Disable and Sign Out** stops them signing in and ends all their sessions at once. **Enable** lets them back in. Their history stays either way.
- **Send Password Reset** emails them a link to choose a new password (see [Reset a password](#reset-a-password)).
- **Reset Two-Factor Authentication** removes their passkeys, for someone who has lost them all along with their recovery codes. They're signed out, and add a new passkey at their next sign-in.
- **Give a Passkey Grant** (under **Passkey Grant**, for someone who signs in only with single sign-on) lets them add one passkey without **Sign In Again**, for an identity provider that doesn't send `auth_time`. It lasts 30 minutes and works only from a sign-in after you give it, so they sign out, sign in again, and add the passkey from their profile. It doesn't sign them in or change anything else. They're told when you give one, and you can **Revoke** it until it's used. Giving, using and revoking one are in the audit log. Only give one when you're sure it's them asking.

You can't do these to yourself: change your own details from your profile. Only an owner can do them to another owner.

### Impersonate someone

To see Huxley as a staff member sees it (to check why they can't see a queue, say), click **Impersonate** on their page, or find them under **Settings → Impersonation**. You need `user:impersonate` (owners have it; give it to others with a custom role). **Settings → Impersonation** needs only that: it lists just the people you may impersonate, so an administrator without `user:read` (who can't open **Settings → Users**) can still use it. Enter a reason (it goes in the audit log), click **Continue With Passkey**, and confirm with your passkey: a password or code doesn't do. Huxley then works as them, with their access, until you click **End** on the banner at the bottom of the screen, sign out, or 30 minutes pass (by default). You're then back in your own session.

You can only impersonate someone when:

- all their roles are at organizations where you hold `user:impersonate`, and
- they hold nothing you don't, wherever they hold it. So impersonating them never lets you do more than you already can.

Owners, service accounts, disabled people and yourself can't be impersonated. If their roles change so that you no longer could, the impersonation ends.

While impersonating, you can't change their password, passkeys, sessions, email or API tokens, manage people, roles or security settings, use the credential vault, see or change other secrets and tokens (such as webhook secrets and runner enrollment tokens), make approvals, decisions or signatures for them, use the Huxley Agent, or start another impersonation. Pages that would show secrets say so instead: a client's **Passwords** tab, **Settings → Development**'s git sources, and a connection's event **Setup** show "not available while impersonating".

Everything you do is in the audit log as **yours, on their behalf**: the start (with your reason), each change you make, and the end. They get a security notice (in Huxley and by email) that you signed in as them. In **Settings → Audit Log**, such events carry an **Impersonating** badge and whom it was for: click the badge to see everything from that impersonation, or the name to see everything done on their behalf. Tick **While impersonating** to see only what was done while impersonating anyone. **Export** then downloads just what the page shows.
Workflows can start on `impersonation.started` (`impersonationId`, `adminId`, `targetType`, `targetId`, `reason`, `expiresAt`) and `impersonation.ended` (with `endedById`), for example to tell a security channel. No workflow step starts an impersonation.

#### See and end impersonations

**Settings → Impersonation** lists the impersonations going on now: who started it, whom they're viewing as, the reason, and when it ends. You see your own (from any tab or browser) and can **End** them. With `impersonation:manage` (owners have it) you see everyone's and can **Force End** any of them: it stops at once, the administrator's next page takes them back to their own session, and a portal session it opened stops working. The audit log records it as `impersonation.ended` with the reason `forced`, by you.

To see the client portal as one of a client's contacts, use **Open Portal As Them** on the contact's page (see [the portal's docs](portal.md#see-the-portal-as-a-contact)).

## Teams

**Settings → Teams** groups people (and service accounts). Members get the team's roles on top of their own, straight away, and lose them when they leave the team.

**Before you start:** you need **Create teams and manage their members** (`team:manage`).

### Create a team and add people

1. Go to **Settings → Teams** and click **New Team**.
2. Type a **Name** (for example "Service desk") and an optional **Description**, then click **Create Team**. Huxley opens the new team.
3. Under **Members**, pick someone in **Add member** and click **Add**. Repeat for each person.
4. Under **Roles**, choose a **Role** and where it applies (**At**), leave **And below** ticked to include sub-organizations, and click **Assign Role**.
Giving a role raises `role.granted` (`assignmentId`, `role`, `roleName`, `inherit`, `userId` or `teamId`, `grantedById`) at that organization, and adding someone to a team raises `team.member_added` (`teamId`, `userId`, `lead`, `addedById`): workflows can start on them to set new people up.

A team member marked **Lead** reviews the other members' timesheets (see [Workforce](workforce.md)).

**Delete Team** removes the team. Members lose the team's roles, but keep their own.

Teams pushed by your identity provider over [SCIM](scim.md) have their members managed by the provider: people you add by hand are removed at its next sync.

## Roles

**Settings → Roles** lists the **Built in** roles and your own (**Custom**) roles. Click a role to see its permissions.

| Built-in role | What it's for |
|---|---|
| **Owner** | Full control of Huxley, including granting and removing the Owner role. |
| **Administrator** | Everything except granting or removing Owner. |
| **Technician** | Day-to-day work: tickets, clients, assets, knowledge, running workflows and similar. |
| **Sales** | Works leads and opportunities, and looks up clients and the catalog. |
| **Marketing** | Runs marketing campaigns and lists and records contacts' consent, and looks up clients and contacts. |
| **Read-only** | Looks at organizations, users, roles, the audit log and most records without changing anything. |

Built-in roles can't be changed. When they don't fit, make your own.

### Create a custom role

**Before you start:** you need **Create, edit, and delete custom roles** (`role:manage`). A custom role can only contain permissions you hold yourself across the whole instance.

1. Go to **Settings → Roles** and click **New Role**.
2. Type a **Role name** (for example "Dispatcher") and an optional **Description**.
3. Tick the permissions it should have. Each one shows a plain description and its id. See the [permission reference](#permission-reference) for what each allows.
4. Click **Create Role**. Huxley opens the new role.

To change it later, tick or untick permissions on the role's page and click **Save Role**.

You can change a custom role later; everyone who holds it gets the change at once. **Delete Role** only works when nobody holds the role.

## Signing in

Staff sign in in one of three ways: email and password followed by a passkey, a passkey alone, or single sign-on with your company's identity provider. [Huxley basics](basics.md#sign-in) shows what this looks like for the person signing in.

### Passwords and passkeys

A **passkey** is a sign-in that uses your fingerprint, face, device PIN or a security key, instead of a code. Signing in with a password always needs a passkey too. There's no way to turn this off.

- **First sign-in.** Someone who signs in with a password gets the **Set Up Your Passkey** wizard, on a page of its own. Nothing else opens, in the app or through the API, until they've added a passkey; they can only finish the wizard or sign out. On a new installation, the first owner adds theirs in the setup wizard instead.
- **Recovery codes.** With their first passkey, people get ten single-use recovery codes, for signing in if they lose their device.
- **After that,** Huxley asks for the passkey after the password. A passkey also signs in on its own.
- **A second passkey** (another device, or a security key) is a good idea. People can't remove their last passkey while they sign in with a password.
- Authenticator apps (six-digit codes) are only for [client portal](portal.md) accounts.

New passwords need at least 12 characters, and Huxley refuses common breached passwords.

::: warning Passkeys belong to your Huxley's web address
Passkeys only work at the address they were created for. If you move Huxley to a different host name, everyone has to add their passkeys again. The address is the server setting `HUXLEY_AUTH__PUBLIC_URL` (see [Configuration](configuration.md#web-addresses-proxies-and-sessions)).
:::

### Require multi-factor sign-in for single sign-on

People who sign in with single sign-on use their identity provider's checks instead of a Huxley passkey. The **MFA Requirements** section of **Settings → Single Sign-On** lets you require a second factor for them anyway, when their provider doesn't report one.

**Before you start:** you need **Set sign-in security policy** (`security:policy:manage`).

1. Go to **Settings → Single Sign-On** and scroll to **MFA Requirements**.
2. Choose who it covers:
   - **Require for Everyone** covers every user.
   - Under **By Role**, click **Require** beside a role to cover everyone holding it, at any organization.
   - Under **By Organization**, choose an **Organization** and click **Require** to cover everyone who can reach it.
3. To undo one, click **Stop Requiring** (or **Stop Requiring for Everyone**).

Covered people whose provider doesn't report multi-factor sign-in must add a passkey in Huxley, and can do nothing else until they have. Within 5 minutes of signing in they add it without a password. After that, **Sign In Again** sends them back to the provider, which must ask them to sign in again and report when they did (`auth_time`, sent by Entra ID, Okta, Google and most others). Their old session ends when the new one starts; their sessions on other devices stay. Whether a provider's sign-in counts is set on the provider itself, with **Counts as multi-factor** (below).

<Screenshot alt="Settings → Single Sign-On, MFA Requirements: the 'Require multi-factor sign-in for everyone' card with its Require for Everyone button, the By role list with a Required badge on Administrator, and the By organization card with an organization picker and Require button" />

### Set up single sign-on

Single sign-on (SSO) lets people sign in with their work account from Microsoft Entra ID, Google, Okta, Authentik, Keycloak or any other OpenID Connect provider.

**Before you start:**

- You need **Set sign-in security policy** (`security:policy:manage`).
- Your Huxley's web address must be set on the server (`HUXLEY_AUTH__PUBLIC_URL`).
- In your identity provider, register Huxley as an application. Its redirect URI is your Huxley address followed by `/login/oidc/callback`, for example `https://huxley.example.com/login/oidc/callback`. Huxley shows the exact address when you add a provider.

Then in Huxley:

1. Go to **Settings → Single Sign-On** and click **Add Provider**.
2. Choose the **Provider**. Fill in the details it asks for, from your identity provider's app registration: for example the **Directory (tenant) id**, or the **Issuer URL**, then the **Client (application) id** and **Client secret**.
3. Set the **Button label**: people see "Sign in with" followed by it.
4. Optionally:
   - **Allowed email domains**: only addresses in these domains can sign in this way.
   - **Create a Huxley account on first sign-in**: people who don't have an account yet get one when they first sign in. Leave it off to allow only people you've added.
   - **Role claim**: the claim in the sign-in token whose values map to Huxley roles, such as `roles` or `groups`.
   - **Counts as multi-factor**: whether a sign-in through this provider satisfies the [multi-factor requirement](#require-multi-factor-sign-in-for-single-sign-on): **When the provider reports MFA (amr claim)**, **Always: the provider enforces MFA**, or **Never: also require a Huxley second factor**.
5. Click **Add Provider**.

**Sign In Again needs `auth_time`.** Huxley asks the provider for a fresh sign-in (`prompt=login` and `max_age=0`) and checks the sign-in token's `auth_time` claim says it happened in the last 5 minutes. A provider that sends no `auth_time` can't show that, so Sign In Again always fails with it, and the person sees a message naming the provider. There's no setting to skip the check: without it, someone at a signed-in computer could add their own passkey to the account. Set the provider to send `auth_time` instead: most do already, and others have an option to include the authentication time in ID tokens. Failed attempts appear in the audit log as `auth.login_failed` with reason `no_auth_time`.

Huxley notes whether the provider sent `auth_time` at each sign-in, and the provider's page under **Settings → Single Sign-On** shows a warning when it didn't: a firm one after a refused **Sign In Again**, and a softer one when only an ordinary sign-in lacked it (some providers send it only when asked for a fresh sign-in). Until the provider is fixed, an administrator can give someone a [one-time passkey grant](#change-or-disable-a-user). The warning lists the people who sign in only with that provider, each with **Give a Passkey Grant** (or when the grant they're waiting on expires); it's also on each person's page under **Settings → Users**.

To give roles based on the provider's groups or app roles, open the provider and, under **Role Mappings**, enter a **Claim value** (a group id or app role), choose the **Role** and where it applies (**At**, with **And below**), and click **Add Mapping**. Mappings apply each time someone signs in.

To create and remove accounts from your identity provider before people sign in, turn on provisioning on the same page: see [Provisioning (SCIM)](scim.md).

<Video title="Setting up single sign-on with Microsoft Entra ID" summary="1–2 minutes: register the app in Entra with the redirect URI, add the provider in Settings → Single Sign-On, map an Entra group to the Technician role, then sign in with the new Sign in with Microsoft button" />

### Reset a password

People who forget their password click **Forgot Password?** on the sign-in page and follow the emailed link. You can also send one for them:

1. Go to **Settings → Users** and click the person.
2. Click **Send Password Reset** and confirm.

The link works once, for 30 minutes. Their current password keeps working until they use it. Both ways need [email](#set-up-email) to be set up. Nobody can send a reset to themselves (change your own password from your profile), and only an owner can send one to another owner.

### If someone loses their passkeys

- **They still have a recovery code:** they click **Use a Recovery Code** after their password.
- **They have no passkeys and no recovery codes:** open their page under **Settings → Users** and click **Reset Two-Factor Authentication**. They add a new passkey at their next sign-in.
- **Every owner is locked out:** someone with access to the server can create a new owner from the command line. See [If every owner is locked out](installation.md#if-every-owner-is-locked-out).

### Sessions and lockouts

People are signed out after 8 hours without activity, and 7 days after they signed in, whatever they're doing. After 5 failed sign-ins, an account locks for a minute, doubling with each further failure up to an hour. Whoever runs your server can change these: see [Configuration](configuration.md#web-addresses-proxies-and-sessions).

Each person can see and end their own sessions under **Active Sessions** on their profile.

## API access

Scripts and other systems can use Huxley's [API](api.md) with an **API token**. A token acts as the person or service account it belongs to, and can be narrowed to fewer permissions, never more.

### Personal API tokens

Anyone can make tokens for their own scripts and tools, under **API Tokens** on their profile:

1. Give it a **Token name**, such as "Reporting script".
2. Choose when it **Expires**: **7 days**, **30 days**, **90 days** or **1 year**.
3. Choose what it **Can use**: **All permissions** (everything your roles allow) or **Only selected permissions**, then tick them.
4. Click **Create Token**. Copy the token straight away: it's shown only once.

**Revoke** stops a token at once.

### Service accounts

A **service account** is an identity for an integration or script rather than a person, such as your RMM sync. It holds roles like a person, but can't sign in to the app: it only uses API tokens.

**Before you start:** you need **Create service accounts and manage their API tokens** (`service_account:manage`).

1. Go to **Settings → Service Accounts** and click **New Service Account**.
2. Type a **Name** (for example "RMM sync") and a **Description**, and click **Create Service Account**. Huxley opens the new service account.
3. Click **Manage Roles** to give it roles, just as for a person.
4. Back on the service account, under **API Tokens**, create a token as above. Service account tokens can also be set to **Never** expire.

To make a token for a service account, you need every permission the token would carry: narrow it with **Only selected permissions** to what you hold. **Disable** stops all its tokens working.

Send a token with each request as `Authorization: Bearer hxp_…`. See [API](api.md).

## Turn modules on or off

Huxley is split into **modules**, such as **Service desk**, **Invoicing** or **Expenses**. A module that's off hides its pages from everyone; its data is kept.

**Before you start:** you need **Turn feature modules on or off** (`platform:modules:manage`).

1. Go to **Settings → Modules**.
2. Click **Turn On** or **Turn Off** beside a module. Some modules need others: turning one on also turns on what it **Requires**.

The automation engine is always on. With no modules, Huxley runs as an automation engine only.

To turn a module off for just part of your tree, for example a division that doesn't do sales, use the **Modules** card on that organization's page under **Settings → Organizations**.

## Set up email

Huxley sends its own email for password resets, invitations, notifications, reports and workflows. Set this up early: without it, password resets and invitations don't work.

**Before you start:** you need **Set up how Huxley sends its own email** (`platform:email:manage`).

1. Go to **Settings → Email**.
2. Under **Send through**, choose **An SMTP server** or **Microsoft 365 (Microsoft Graph)**, and fill in its details.
3. Type an address in **Send a test email to** and click **Send Test Email** to try the settings without saving them.
4. Click **Save**.

Service desk mailboxes send their replies with their own settings, under **Settings → Mailboxes**. See [Email](operations.md#email) for what each field means and how to set email up from the command line.

## Branding

You can put your own name, logo, favicon and colours on Huxley, for your staff and, separately, for your clients' portal. See [Themes and branding](theming.md).

## Notifications

The bell in the app, and email, tell people about changes to their account and access as they happen. Each person chooses how they get each kind of notification on their profile, except security notices (such as a new passkey on their account), which always arrive both ways.

### Sending notifications

You can send an announcement by hand to staff or to clients, for example about planned maintenance.

**Before you start:** you need **Send announcements** (`notification:send`). Owners and Administrators have it. To send to staff, you need it at the top organization; to send to clients, at their organizations, with the client portal on.

1. Click the bell, then **Send Notification**.
2. Write a **Title** and a **Message** (markdown works), and optionally a **Link**.
3. Choose the **Severity**: info, warning or critical.
4. Tick **Also email it** if you want it emailed too. For clients, you can set when the portal banner stops showing (**Banner Ends**).
5. Choose who gets it:
   - Under **Staff**: **Everyone**, or chosen teams, roles or people.
   - Under **Client Contacts in the Portal**: all the clients you can reach, or chosen clients (with their sub-organizations), optionally only client admins.
6. Click **Check Who It Reaches** to count the people, then click **Send**.

Staff see it in the bell. Client contacts see it as a banner in the portal until they read or dismiss it (or it ends), and under **Notifications** there. It's emailed when you ask, unless the person turned announcement emails off; **critical** ones always arrive and are always emailed when you ask.

**Sent Notifications** (click the bell, then **Sent Notifications**) lists what's been sent, how many it reached and how many have read it. On an announcement's page, **End Banner Now** ends its portal banner early.

Workflows can send announcements too, with the [`core.announce`](workflows.md#steps) step. The history shows those as from the workflow. Each announcement sent raises `announcement.sent` (`announcementId`, `title`, `severity`, `email`, `staffRecipients`, `clientRecipients`, `clientOrgIds`, `runId` and `link`) for workflows to start on.

## Permission reference

Every permission Huxley checks, grouped by area. **Per organization** permissions apply where the role is given (and below, if it's inherited). **Whole instance** permissions only count when held at the top organization.

### Organizations, people and access

| Permission | What it allows | Applies |
|---|---|---|
| `org:read` | View organizations | Per organization |
| `org:create` | Create sub-organizations | Per organization |
| `org:update` | Rename organizations | Per organization |
| `org:move` | Move organizations within the tree | Per organization |
| `org:archive` | Archive organizations | Per organization |
| `org:settings:manage` | Change organization settings, such as branding and numbering, and lock them for sub-organizations | Per organization |
| `user:read` | View users | Whole instance |
| `user:create` | Create users | Whole instance |
| `user:update` | Edit users and enable or disable them | Whole instance |
| `user:impersonate` | Sign in as a staff member to see what they see, with your passkey and a reason (recorded in the audit log). Only people whose roles are all where you hold this, and who hold nothing you don't | Per organization |
| `portal:impersonate` | Open the client portal as one of a client's contacts, read-only, with your passkey and a reason (recorded in the audit log) | Per organization |
| `impersonation:manage` | See everyone's active impersonations and force them to end | Whole instance |
| `role:read` | View roles | Whole instance |
| `role:manage` | Create, edit, and delete custom roles | Whole instance |
| `role_assignment:manage` | Grant and remove roles at an organization | Per organization |
| `audit:read` | View the audit log: everything, held at the root; an organization's own events (and those below it), held there | Per organization |
| `custom_field:manage` | Define custom fields | Whole instance |
| `tag:manage` | Create, rename, and delete tags | Whole instance |
| `team:manage` | Create teams and manage their members | Whole instance |
| `notification:send` | Send announcements: to staff, held at the top; to client contacts in the portal, held at their organizations | Per organization |
| `service_account:manage` | Create service accounts and manage their API tokens | Whole instance |
| `security:policy:manage` | Set sign-in security policy, such as requiring two-factor authentication | Whole instance |

### Platform

| Permission | What it allows | Applies |
|---|---|---|
| `platform:modules:manage` | Turn feature modules on or off | Whole instance |
| `platform:runners:manage` | Enrol, register and revoke script runners | Whole instance |
| `platform:datasets:sql` | Run read-only SQL over every organization's dataset rows | Whole instance |
| `platform:jobs:manage` | See workflow jobs that failed repeatedly and retry them | Whole instance |
| `platform:email:manage` | Set up how Huxley sends its own email (SMTP or Microsoft Graph) and send test messages | Whole instance |
| `platform:updates:manage` | See which Huxley version is running and check for new releases | Whole instance |
| `platform:retention:manage` | Set how long workflow runs, events, notifications and AI call records are kept | Whole instance |
| `platform:backup:manage` | Set up built-in system backups (where they go, the public keys they're encrypted to, the schedule), run one now and see their history | Whole instance |
| `platform:audit_streams:manage` | Stream the audit log to a SIEM, and change or remove the streams | Whole instance |
| `platform:file_scans:manage` | See uploads the malware scan quarantined or couldn't check, and scan them again or delete them | Whole instance |

### Automation (Engine)

| Permission | What it allows | Applies |
|---|---|---|
| `workflow:read` | View workflows and their runs | Per organization |
| `workflow:write` | Create and edit workflow drafts, and test-run them | Per organization |
| `workflow:publish` | Publish and archive workflows | Per organization |
| `workflow:run` | Start and cancel runs of published workflows | Per organization |
| `integration:read` | View integrations and their actions | Per organization |
| `integration:manage` | Import integrations from OpenAPI specs and update them | Per organization |
| `connection:read` | View connections (never their secrets) | Per organization |
| `connection:manage` | Create connections and change their credentials | Per organization |
| `form:submit` | Fill in forms, which starts their workflows | Per organization |
| `form:manage` | Create and change forms | Per organization |
| `script:read` | View scripts in the library | Per organization |
| `script:manage` | Add scripts to the library and change them | Per organization |
| `snippet:read` | View snippets (reusable text for workflows) | Per organization |
| `snippet:manage` | Add snippets and change them | Per organization |
| `report:read` | View reports and report blocks, and render reports (with each data source's own permission) | Per organization |
| `report:manage` | Add, change, publish and delete reports and report blocks, and choose the reports record PDFs use | Per organization |
| `engine_project:read` | View engine projects (groups of workflows, forms, scripts, snippets and datasets) | Per organization |
| `engine_project:manage` | Create, change and archive engine projects, and add items to them or take items out (with the items' own permission to change them) | Per organization |
| `pack:install` | Install, upgrade and export packs | Per organization |
| `git_sync:manage` | Connect an organization to a Git repository, where what it publishes is committed | Per organization |
| `dataset:read` | View datasets and their rows | Per organization |
| `dataset:manage` | Create and change datasets, and write their rows | Per organization |
| `variable:manage` | Set organization variables and secrets for workflows, and lock them for sub-organizations | Per organization |
| `dashboard:read` | View dashboards and keep personal ones | Per organization |
| `dashboard:manage` | Add, change and delete shared dashboards | Per organization |
| `link:read` | See links on Home | Per organization |
| `link:manage` | Add, change and delete links | Per organization |

### AI

| Permission | What it allows | Applies |
|---|---|---|
| `ai:manage` | Set up the AI provider (with its key and budget) and see AI usage | Per organization |
| `ai:use` | Use the AI assistant (it acts with your own permissions) | Per organization |

### Clients, service desk and projects

| Permission | What it allows | Applies |
|---|---|---|
| `crm:read` | View company details, contacts and sites | Per organization |
| `crm:manage` | Create and change contacts and sites, and edit company details | Per organization |
| `crm:configure` | Keep the list of roles people hold on clients' account teams, and set up maps: the tile server and site address lookup | Whole instance |
| `ticket:read` | View tickets, their notes and activity | Per organization |
| `ticket:write` | Create and work tickets: change them, add notes, change status, assign | Per organization |
| `ticket:escalate` | Escalate tickets to the next support tier, and approve or decline others' escalation requests (without it, people who work tickets ask for escalation) | Per organization |
| `project:read` | View projects, their phases, milestones, tasks and budget | Per organization |
| `project:write` | Work projects: add tasks and mark milestones reached | Per organization |
| `project:manage` | Create and change projects, their budgets and templates | Per organization |
| `servicedesk:configure` | Set up service queues, support tiers, SLA policies and mailboxes | Whole instance |
| `mailbox:ingest` | Post email to service desk mailboxes (for a mail server's forwarding) | Whole instance |
| `kb:read` | Read published knowledge base articles | Per organization |
| `kb:write` | Write knowledge base articles and submit them for review | Per organization |
| `kb:publish` | Approve, reject, publish and archive knowledge base articles, and keep their categories | Per organization |
| `vault:read` | See credential vault items (never their secrets) and who revealed them | Per organization |
| `vault:reveal` | Reveal credential vault secrets (each reveal is logged and audited) | Per organization |
| `secret_link:create` | Make [secret links](secret-links.md) for an organization, and see and expire your own | Per organization |
| `secret_link:manage` | See, expire and delete everyone's secret links at an organization | Per organization |
| `secret_link:configure` | Set secret links' defaults and limits | Whole instance |
| `asset:read` | View assets, their relationships and impact | Per organization |
| `asset:write` | Add, change, relate and delete assets | Per organization |
| `cmdb:configure` | Keep asset types and their fields | Whole instance |
| `discovery:read` | See the devices [network discovery](discovery.md) found, and its scans and profiles | Per organization |
| `discovery:review` | Approve, merge and ignore devices network discovery found | Per organization |
| `discovery:manage` | Set up network discovery: profiles, collectors, a client's opt-in, and scanning now | Per organization |
| `vault:manage` | Add, change and delete credential vault items and their secrets | Per organization |

### Huxley Agent

| Permission | What it allows | Applies |
|---|---|---|
| `agent:read` | See Huxley Agent devices and enrolment tokens | Per organization |
| `agent:manage` | Create enrolment tokens, and approve and revoke Huxley Agent devices | Per organization |
| `agent:run` | Run approved scripts on Huxley Agent devices, and see their results | Per organization |
| `agent:approve` | Approve script versions to run on Huxley Agent devices, signing each approval with your passkey | Per organization |

### Workforce and time

| Permission | What it allows | Applies |
|---|---|---|
| `workforce:read` | See people's skills, certifications and availability | Whole instance |
| `time_off_reason:read` | See why people are away: the kind of time off (e.g. sick) and its notes. People see their own, and workforce managers everyone's | Whole instance |
| `workforce:manage` | Keep the skills and certifications catalogs, verify skills, and set what work requires | Whole instance |
| `timesheet:submit` | Submit your own timesheets | Whole instance |
| `timesheet:approve` | Approve, reject and reopen the timesheets of people in teams you lead | Whole instance |

### Development

| Permission | What it allows | Applies |
|---|---|---|
| `dev:read` | View development stories, epics and iterations | Per organization |
| `dev:write` | Create and work development stories and epics, and plan iterations | Per organization |
| `dev:configure` | Set up development: workflow states, labels and Git sources | Whole instance |

### Sales, catalog and agreements

| Permission | What it allows | Applies |
|---|---|---|
| `catalog:read` | View the product catalog: products, services and bundles | Per organization |
| `catalog:manage` | Add, change and retire products, services and bundles, with their costs and prices | Per organization |
| `cost:read` | See costs and margins: product costs, quote and order line costs, quote margins, estimate costs, purchase and stock costs | Per organization |
| `agreement:read` | View agreements: what they cover, their rates and lines, and how time falls under them | Per organization |
| `agreement:manage` | Add, change and cancel agreements, their coverage, rates and lines | Per organization |
| `sales:read` | View leads, opportunities and the pipeline | Per organization |
| `sales:write` | Capture and work leads, convert them, and create, change and move opportunities | Per organization |
| `sales:configure` | Keep the pipeline's stages, the win and loss reasons, and the quote review rules | Whole instance |
| `sales:review:override` | Send a quote that needs review without an approved review (it's recorded) | Per organization |
| `marketing:read` | View marketing campaigns, their members and results, lists, and contacts' marketing consent | Per organization |
| `marketing:manage` | Add and change campaigns and lists, add members and record their responses, and record consent | Per organization |
| `marketing:configure` | Set how marketing email works: the consent rule, the send rate, tracking and the footer | Whole instance |

### Supply chain

| Permission | What it allows | Applies |
|---|---|---|
| `inventory:read` | View stock, locations, serial numbers and movements | Per organization |
| `inventory:write` | Receive, move, adjust and return stock, and allocate parts to tickets and projects | Per organization |
| `inventory:configure` | Keep locations (warehouses, bins, vehicles), which products are stocked, and reorder points | Per organization |
| `vendor:read` | View the vendors directory and which clients use each vendor | Per organization |
| `vendor:manage` | Keep the vendors directory and mark which clients use each vendor | Per organization |
| `procurement:read` | View purchase orders | Per organization |
| `procurement:write` | Draft and submit purchase orders, mark them ordered, and receive deliveries | Per organization |
| `procurement:approve` | Approve or send back purchase orders over the approval threshold, and set the threshold | Per organization |

### Billing and expenses

| Permission | What it allows | Applies |
|---|---|---|
| `billing:read` | View invoices, billing runs and what's still unbilled | Per organization |
| `billing:write` | Run billing, edit, hold and void draft invoices, and make credit memos | Per organization |
| `billing:approve` | Approve invoices for sending and syncing | Per organization |
| `billing:configure` | Keep billing settings (the default hourly rate, currency and payment terms) and, at the top, the invoice review rules | Per organization |
| `billing:review:override` | Approve an invoice that needs review without an approved review (it's recorded) | Per organization |
| `expense:write` | Log your own expenses and mileage, with receipts, against tickets, projects and clients | Per organization |
| `expense:read` | View everyone's expenses | Per organization |
| `expense:approve` | Approve and reject expense reports | Per organization |
| `expense:configure` | Keep expense categories, limits and mileage rates | Whole instance |

### Document signing

| Permission | What it allows | Applies |
|---|---|---|
| `sign:read` | View envelopes, their audit trails and signed copies | Per organization |
| `sign:send` | Send documents for signature, and remind, void and copy envelopes | Per organization |
| `sign:template:write` | Keep signing templates | Per organization |
| `sign:configure` | Keep signing settings and the sealing certificate | Whole instance |

### Compliance and advisory

| Permission | What it allows | Applies |
|---|---|---|
| `grc:read` | View compliance frameworks, controls and programs | Per organization |
| `grc:assess` | Record how controls are implemented, keep evidence, and run assessments | Per organization |
| `grc:manage` | Import compliance frameworks and keep the control set and its mappings | Whole instance |
| `risk:manage` | Keep the risk register: risks, scores and treatments, and asking clients to accept risks | Per organization |
| `advisory:read` | View client profiles, alignment with standards, and advisory plans | Per organization |
| `advisory:advise` | Run alignment and business reviews, and keep recommendations, roadmaps and budgets | Per organization |
| `advisory:manage` | Keep the standards library, service tiers and review templates | Whole instance |

## Technical details

For scripts and integrations, the same tasks are in the API (see the [API reference](https://docs.usehuxley.io/api/reference/)):

- Users: `GET /api/v1/users` (`?q=` finds people by name or email, `?kind=human|service`, `?sort=-lastLoginAt` sorts, paging with `offset`), `PATCH /api/v1/users/{id}` (for example `displayName`), and `POST /api/v1/users/{id}/password-reset`.
- Organization settings: `PUT` and `DELETE /api/v1/orgs/{id}/settings/{key}`.
- Announcements: `POST /api/v1/announcements`, and `GET` for the history.

Every change on this page is recorded in the audit log (**Settings → Audit Log**). See [The audit log](operations.md#the-audit-log).

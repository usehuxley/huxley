# Users and access

Who can sign in to Huxley, how, and what they can reach.

## Organizations and roles

Your MSP and its clients form a tree of organizations. People hold **roles** at an organization, and a role applies there and to every organization below it. So a technician with a role at your MSP works across every client, and a client's own administrator sees only their organization.

**Settings → Roles** has the built-in roles and your own (custom roles, which hold only permissions you have yourself). Granting or removing a role at an organization needs `role_assignment:manage` there, and every permission the role carries: someone allowed to assign roles can't hand out, or take away, more than they hold. Owners can grant any role but Owner to anyone, and only owners grant Owner.

The first user, made when Huxley is installed, holds the **Owner** role at the root organization. If every owner is locked out, `huxley admin create-user --owner` makes a new one from the server's command line (see [Installing](installation.md#if-every-owner-is-locked-out)).

Organizations carry your own details too: **custom fields** (typed, optionally required, and optionally limited to one client's part of the tree), **tags** and **attachments**.

## Teams

**Settings → Teams** groups people and service accounts. Roles granted to a team apply to every member, on top of their own roles. Teams are also how work is assigned, for example in the [service desk](servicedesk.md).

## Signing in

### Passwords and passkeys

Signing in with a password always needs a passkey too (ADR-124): a fingerprint, face, device PIN or security key. There's no way to turn this off.

- **The first sign-in** with a password goes straight to the profile, to add a passkey. Nothing else works until one is added. On a new instance the first owner adds theirs as the first step of the setup wizard instead. The first passkey comes with ten single-use **recovery codes**, for signing in if a device is lost.
- **After that**, Huxley asks for the passkey after the password. A passkey also signs in on its own, without the password.
- **Add a second passkey** (another device, or a security key) from the profile. The last one can't be removed while you sign in with a password.
- Authenticator apps (six-digit codes) are only for [portal](portal.md) accounts.

Passkeys are bound to `HUXLEY_AUTH__PUBLIC_URL`, so the API won't start without it (see [Configuration](configuration.md#web-addresses-proxies-and-sessions)).

People who sign in with [single sign-on](#single-sign-on) leave MFA to their identity provider. **Settings → Security** can require multi-factor sign-in for them anyway, for everyone, for particular roles or for particular organizations: when their provider doesn't report it, they must add a passkey in Huxley and can do nothing else until they have.

If someone loses every passkey and every recovery code, an administrator removes them under **Settings → Users**, and the person adds a new passkey at their next sign-in. Only an owner can do that for another owner.

### Password resets

An administrator (`user:update`) can correct someone's name: **Settings → Users → (the user) → Edit Name**, or `PATCH /api/v1/users/{id}` with `displayName`. If single sign-on or SCIM manages the user, their identity provider may set it back.

People who forget their password can ask for a reset link on the sign-in page (**Forgot Password?**). An administrator can also send one: **Settings → Users → (the user) → Send Password Reset** (`user:update`). The link works once, for 30 minutes, and their current password keeps working until they use it. Only an owner can send one to another owner, and nobody can send one to themselves: change your own password from your profile. Both need [email](operations.md#email) to be set up. In the API, it's `POST /api/v1/users/{id}/password-reset`.

### Single sign-on

**Settings → Single Sign-On** connects Microsoft Entra ID, Google, Okta, Authentik, Keycloak, or any OpenID Connect provider. For each one you can:

- restrict it to your email domains;
- create accounts the first time someone signs in;
- map group or app-role claims to Huxley roles.

The redirect URI to register with the provider is `<HUXLEY_AUTH__PUBLIC_URL>/login/oidc/callback`. To create and remove accounts from your identity provider ahead of sign-in, see [Provisioning (SCIM)](scim.md).

### Sessions and lockouts

Sessions end after a period without activity, and after a fixed time whatever happens. Accounts lock for a while after repeated failed sign-ins. The lengths are settings: see [Configuration](configuration.md#web-addresses-proxies-and-sessions).

## API access

- **Personal access tokens:** people create them on their profile, for their own scripts and tools. They're scoped and expire within a year.
- **Service accounts:** administrators create them under **Settings → Service Accounts**. They're identities for integrations rather than people: they hold roles like anyone else, and sign in with API tokens only. Making a token for one needs `service_account:manage` and, like granting roles, every permission the token would carry: narrow it with scopes to what you hold.

Send a token as `Authorization: Bearer hxp_…`.

## Notifications

The bell in the app, and email, tell people about changes to their account and access as they happen. Each person chooses how they get each kind of notification, except security notices, which always arrive both ways.

### Sending notifications

People with `notification:send` (Owners and Administrators, and any role given it) can send a notification by hand from **Notifications → Send Notification** (ADR-135): a title, a message in markdown, an optional link, a severity (info, warning or critical), whether to also email it, and an optional time its portal banner ends.

- **Staff:** everyone, chosen teams, holders of chosen roles, or chosen people. Needs `notification:send` at the top. It arrives in the bell; it's emailed when you ask and they haven't turned announcement emails off. **Critical** ones always arrive, and are always emailed when you ask.
- **Clients:** all the clients you can reach, or chosen clients (with their sub-organizations), optionally only client admins. You reach the clients where you hold `notification:send` and the portal is on. Contacts see it as a banner in the portal until they read or dismiss it (or it ends), and under **Notifications** there. It's emailed when you ask, unless the contact turned announcement emails off in the portal; **critical** ones are emailed regardless.
- **Check Who It Reaches** counts the people before you send. **Sent Notifications** lists what's been sent, with how many it reached and how many have read it; an announcement's page can end its portal banner early.

The API is `POST /api/v1/announcements` (and `GET` for the history); see the API reference. Workflows can send them too, with the [`core.announce`](workflows.md#steps) step: to the clients of the workflow's organization and below, and to staff from the top organization. The history shows those as from the workflow.

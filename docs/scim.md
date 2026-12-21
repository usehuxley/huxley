# Provisioning (SCIM)

Provisioning lets your identity provider, such as Microsoft Entra ID or Okta, create, update and disable Huxley accounts for you. People get an account when they're assigned the Huxley app, it changes when their details change, and it's disabled the moment they're unassigned or leave. Groups you push become Huxley teams, and the identity provider keeps their members up to date.

**Who this is for:** Huxley administrators who manage staff accounts from an identity provider.

**Before you start:**

- Set up [single sign-on](accounts.md#set-up-single-sign-on) with the same provider first. Provisioning belongs to a sign-in provider, and the people it creates sign in through that provider, with no Huxley password.
- You need **Set sign-in security policy** (`security:policy:manage`) in Huxley, and an administrator account in your identity provider.
- Your Huxley's web address must be set on the server (`HUXLEY_AUTH__PUBLIC_URL`): the tenant URL is built from it.

SCIM (System for Cross-domain Identity Management) is the standard identity providers use to send account changes to other apps.

## Turn on provisioning in Huxley

1. Go to **Settings → Single Sign-On** and click the provider.
2. In the **Provisioning (SCIM)** card, click **Turn On Provisioning**.
3. Copy the **Tenant URL** and the secret token into your identity provider (below). The token is shown only once.

The tenant URL is your Huxley address followed by `/scim/v2`, for example `https://huxley.example.com/scim/v2`. The card's **Status** then shows how many people and teams have been provisioned, and when the provider last called.

If you lose the token, click **Make a New Token**. The old one stops working straight away, so update your identity provider at once.

<Screenshot alt="A provider's page under Settings → Single Sign-On: the Provisioning (SCIM) card showing the Tenant URL, Status 'On · 12 people and 3 teams provisioned', the one-time secret token box, and the Make a New Token and Turn Off buttons" />

::: tip For server operators
If you run your own reverse proxy, send `/scim/*` to the API, as you do for `/api/*`. The bundled Caddyfile already does.
:::

## Connect your identity provider

### Microsoft Entra ID

1. In the Huxley enterprise application, open **Provisioning**, then **Get started**, and set **Provisioning Mode** to **Automatic**.
2. **Tenant URL:** the tenant URL. **Secret Token:** the token. Choose **Test Connection**.
3. Under **Mappings**, keep the user attributes `userName`, `active`, `displayName`, `emails[type eq "work"].value`, `name.givenName`, `name.familyName` and `externalId`. Remove any other attributes. Huxley ignores attributes it doesn't store, but fewer means quicker cycles.
4. Assign users and groups to the application, then turn **Provisioning Status** on.

### Okta

1. In the Huxley app integration, under **General**, set provisioning to **SCIM**.
2. Under **Provisioning → Integration**:
   - **SCIM connector base URL:** the tenant URL.
   - **Unique identifier field for users:** `userName`.
   - **Supported provisioning actions:** Push New Users, Push Profile Updates and Push Groups.
   - **Authentication Mode:** HTTP Header, with the token as the bearer token.
3. Under **Provisioning → To App**, enable Create Users, Update User Attributes and Deactivate Users.

### Other providers

JumpCloud, OneLogin, Authentik, Keycloak (with a SCIM plugin) and others work the same way: a base URL and a bearer token. Huxley supports the parts of SCIM 2.0 that identity providers use:

- Users and Groups.
- `eq` filters on `userName`, `externalId` and `emails.value` (users), and on `displayName` and `externalId` (groups).
- Paging, PUT, and PATCH, including Entra's and Okta's styles.
- The discovery endpoints.

## What provisioning does in Huxley

| In the identity provider | In Huxley |
|---|---|
| A user is assigned | A user is created, with their email verified by the provider. If someone with that email already exists, they're linked instead: their roles and history are kept. |
| Their name or email changes | It changes in Huxley. |
| They're deactivated or unassigned | They're **disabled** and every session ends at once. Reactivating them restores access. |
| They're deleted | They're disabled, removed from the provider's teams, and unlinked. The user and everything they did stay, for the audit log. |
| A group is pushed | A team is created, or an existing team with that name that no other provider manages is adopted. |
| Members change | The team's members change to match. The provider is the source of truth: people added to the team by hand in Huxley are removed at its next sync. |
| A group is deleted | The team is removed, and with it the roles it held. |

**Roles stay in Huxley.** Give roles to provisioned teams in **Settings → Teams**. Their members get the roles as the identity provider adds them. You can also map sign-in claims to roles on the provider (role mappings); those apply when someone signs in.

Everything provisioning does is in the audit log (`user.provisioned`, `user.deprovisioned`, `team.provisioned` and the usual user and team records). The actor is the system, by way of the API.

## Turn provisioning off

Click **Turn Off** in the provider's **Provisioning (SCIM)** card. This removes the token. What was provisioned stays as it is, and you manage it by hand from then on.

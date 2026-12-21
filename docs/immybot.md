# ImmyBot

The ImmyBot pack connects Huxley to your ImmyBot instance. It keeps ImmyBot's computers in Huxley as your clients' [assets](assets.md), and lets technicians run ImmyBot maintenance on a computer from a ticket, with the outcome saved on the ticket.

**Who this is for:** administrators setting up the connection. Once it's set up, technicians use it from tickets without needing this page.

**Before you start:**

- You need to **install packs** (`pack:install`), **manage integrations** (`integration:manage`), **manage datasets** (`dataset:manage`) and **edit workflows** (`workflow:write`) to install the pack, and **manage connections** (`connection:manage`) to connect it. Owners and administrators have all of these.
- To turn computers into assets, the **Assets** module must be on, and you need to **set up assets** (`cmdb:configure`) for **Settings → Asset Sync**.
- Admin access to ImmyBot and to your Microsoft Entra admin center.

## What the pack adds

The **ImmyBot** pack (`huxley/immybot`) is published by Huxley in the community [pack registry](packs.md#integration-packs). It brings:

- **The `immybot` integration**, for tenants, computers and maintenance sessions.
- **The *Sync ImmyBot computers* workflow** and the **ImmyBot computers** dataset. Every hour, the workflow reads every computer from ImmyBot into the dataset, 500 at a time, and runs your asset mappings on it.
- **The *Run ImmyBot maintenance on a computer* workflow.** It starts a maintenance session on a computer, waits up to 30 minutes, and, given a ticket, adds the outcome and the session's last log lines to it as an internal note.

## Set it up

1. **Register an app in Entra.** In your Entra admin center, register an app with the default settings and add a client secret. Note the app's client (application) ID and the secret's value. The app needs no Microsoft Graph permissions.
2. **Let the app into ImmyBot.**
   1. In Entra, under **Enterprise applications**, open the app and copy its **object ID**. This is not the application ID.
   2. In ImmyBot, under **People**, add a person with that object ID as their **AD External ID**.
   3. Create a user from that person and give it admin rights.
3. **Install the pack.** Go to **Engine → Integrations → Add Integration**, click **Review** on **ImmyBot**, then **Install**. (Or upload the `.hxpack` under **Settings → Packs**; see [Install a pack](packs.md#install-a-pack).)
4. **Create the connection.** Open the **ImmyBot** integration and, under **Connections**, fill in:
   - **Connection name:** anything you like, such as `ImmyBot`. If you have more than one ImmyBot connection, choose which one the pack uses in **Settings → Packs** (see [Connections a pack needs](packs.md#connections-a-pack-needs)).
   - **Organization:** your MSP.
   - **Client ID** and **Client secret:** the Entra app's.
   - **Scopes:** leave empty. Huxley asks for `https://<instance>.immy.bot/.default`.
   - **instance:** your ImmyBot subdomain, such as `acme` for `acme.immy.bot`.
   - **tenant:** your Entra tenant's ID or primary domain, such as `contoso.onmicrosoft.com`.

   Then click **Create Connection**. See [Connect an integration](integrations.md#connect-an-integration).

Huxley gets a token from Entra when it needs one and reuses it until it nearly expires. ImmyBot accepts the token because the app is an ImmyBot user. ImmyBot allows 120 requests a minute per credential.

<Screenshot alt="The ImmyBot integration's Connections card with the new connection form filled in: Connection name 'ImmyBot', Organization set to the MSP, Client ID, Client secret, an empty Scopes field, instance 'acme' and tenant 'contoso.onmicrosoft.com', and the Create Connection button" />

## Turn computers into assets

1. **Run the sync once.** Go to **Engine → Workflows**, open *Sync ImmyBot computers* (in the **Packs → ImmyBot** folder), switch on its schedule trigger, publish, and run it once. It fills the **ImmyBot computers** dataset.
2. **Tell Huxley which client is which.** On each client organization, add a [variable](workflows.md) named `immybot_tenant_id` holding that client's tenant ID in ImmyBot.
3. **Add a mapping.** Go to **Settings → Asset Sync** and click **New Mapping**:
   - **Dataset:** *ImmyBot computers*; **Source:** `immybot`.
   - **Match existing assets by (in order):** **Id in the source** from the `id` column, then **Serial number** from `serial`.
   - **Fill in from:** the name, serial number and manufacturer from their columns.
   - **Each asset belongs to:** **The organization whose variable matches a column**, with **Column** `tenant_id` and **Organization variable** `immybot_tenant_id`.
   - Click **Save**.
4. Click **Preview** beside the mapping to check what it would do, then **Sync Now**.

Each hourly sync then updates the assets too.

::: tip
If you use both ImmyBot and [ConnectWise Automate](cwautomate.md), let one of them create new assets. Give the other's mapping the same match keys with **Create assets for rows that match none** unticked, so each computer stays one asset.
:::

## Run maintenance from a ticket

Make *Run ImmyBot maintenance on a computer* an [Action](forms.md) on tickets, or start it from another workflow or by hand from **Engine → Workflows**. It asks for:

- **ImmyBot computer ID**
- **What to run:** `full` (everything deployed to the computer), `detection` (report what maintenance would change, without changing anything; useful before a full run) or `inventory`
- **Also install Windows updates** (off by default)
- **Reboots:** `Suppress` (the default), `Prompt`, `Normal` or `Force`
- **Ticket (to add the outcome to)**, optional

If the computer already has a session running, the workflow follows that one instead of starting another. Its outputs are `session_id`, `status` and `passed`.

<Video title="Running ImmyBot maintenance from a ticket" summary="45–60s: on a ticket, choose the Run ImmyBot maintenance action, enter the computer ID, pick detection, submit, then show the run finishing and the internal note on the ticket with the outcome and log lines" />

## Technical details

**Actions:** `listTenants`; `listComputers` (`filter`, `tenantId`; pages by `skip` and `take`, 500 a page, until ImmyBot's `count`, so `all_pages` and **Each page** follow them, see [Paging](workflows.md#paging)); `getComputer`, `isComputerOnline`, `reinventoryComputer`; `runMaintenance` (start sessions on computers or whole tenants); `getSession`, `getSessionLogs`, `cancelSession`; `latestActionsForComputer`.

**The sync** pages through `listComputers` with an **Each page** block (pack version 1.2.0 and later), so only one page is held at a time however many computers there are.

**Dataset columns:** `id`, `name`, `tenant_id`, `tenant_name`, `online`, `onboarding`, `os`, `manufacturer`, `model`, `serial`, `domain`, `ip`, `last_user`, `primary_user_email`, `pending_reboot` and `os_end_of_life`.

**The rest of ImmyBot's API.** The integration covers the operations the pack uses. ImmyBot's full API, over 500 operations, is described at `https://<instance>.immy.bot/swagger`. [Import that spec](integrations.md#import-your-own-api) as a separate integration if you need the rest; the same connection details work for it.

**Where the details come from.** The integration follows the OpenAPI spec an ImmyBot instance publishes (API v1). It's tested against a mock server, not a live instance.

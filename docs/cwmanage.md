# ConnectWise Manage

The ConnectWise Manage pack connects Huxley to ConnectWise PSA (formerly Manage). Workflows can read and update its tickets, companies, contacts, configurations and time entries. They can also start when one of those records changes in ConnectWise, and the pack keeps ConnectWise's configurations in Huxley as your clients' [assets](assets.md).

**Who this is for:** administrators setting up the connection, and workflow authors using it.

**Before you start:**

- To install the pack you need these permissions: **install packs** (`pack:install`), **manage integrations** (`integration:manage`), **manage datasets** (`dataset:manage`) and **edit workflows** (`workflow:write`). To connect it you need **manage connections** (`connection:manage`). Owners and administrators have all of these.
- To turn configurations into assets, the **Assets** module must be on, and you need to **set up assets** (`cmdb:configure`) for **Settings → Asset Sync**.
- Admin access to ConnectWise PSA, to create an API member.
- For events, Huxley must be reachable from the internet at its public URL, so ConnectWise can call it.

## What the pack adds

The **ConnectWise Manage** pack (`huxley/cwmanage`) is published by Huxley in the community [pack registry](packs.md#integration-packs). It brings:

- **The `cwmanage` integration.** It covers tickets and their notes, companies, contacts, configurations, time entries, members, service boards with their statuses and types, and priorities. List actions follow every page for you.
- **Events** for when a ticket, company, contact or configuration is created, changed or deleted (see [React to changes in ConnectWise](#react-to-changes-in-connectwise)).
- **The *Sync ConnectWise configurations* workflow** and the **ConnectWise configurations** dataset. Every hour, the workflow reads ConnectWise's configurations into the dataset and runs your asset mappings on it.

## Set it up

1. **Create an API member in ConnectWise.** Go to **System → Members → API Members** and add one for Huxley. Give it a security role that allows what your workflows do. For events, the role must also be allowed to add and remove callbacks. Open the member's **API Keys** tab, add a key, and note the **public** and **private** keys. The private key is shown only once.
2. **Get a ClientID** from the ConnectWise developer portal ([developer.connectwise.com/ClientID](https://developer.connectwise.com/ClientID)). ConnectWise requires one on every API call.
3. **Install the pack.** Go to **Engine → Integrations → Add Integration**, click **Review** on **ConnectWise Manage**, then **Install**. You can also upload the `.hxpack` under **Settings → Packs** (see [Install a pack](packs.md#install-a-pack)).
4. **Create the connection.** Open the **ConnectWise Manage** integration and, under **Connections**, fill in:
   - **Connection name:** anything you like, such as `ConnectWise`. If you have more than one ConnectWise Manage connection, choose which one the pack uses in **Settings → Packs** (see [Connections a pack needs](packs.md#connections-a-pack-needs)).
   - **Organization:** your MSP.
   - **Username:** your ConnectWise company ID, a plus sign, then the public key, such as `contoso+AbCdEf123`. The company ID is the one you type when you sign in to ConnectWise.
   - **Password:** the private key.
   - **Client ID:** your ClientID.
   - **site:** your API host. In the cloud this is `api-na.myconnectwise.net`, `api-eu.myconnectwise.net` or `api-au.myconnectwise.net` (with `api-` in front). On your own server it's the server's host name.
   - **codebase:** leave it as `v4_6_release`.

   Then click **Create Connection**. See [Connect an integration](integrations.md#connect-an-integration).

To check the connection, run the **Read the server's version** action (`getSystemInfo`) from a test workflow.

<Screenshot alt="The ConnectWise Manage integration's Connections card with the new connection form filled in: Connection name 'ConnectWise', Organization set to the MSP, Username 'contoso+AbCdEf123', Password, Client ID, site 'api-na.myconnectwise.net', codebase 'v4_6_release', and the Create Connection button" />

## React to changes in ConnectWise

Publish a workflow with an **Integration event** trigger on the `cwmanage` integration and pick the events it wants:

| Event | When |
|---|---|
| `ticket.added`, `ticket.updated`, `ticket.deleted` | A service ticket is created, changed or deleted |
| `company.added`, `company.updated`, `company.deleted` | A company is created, changed or deleted |
| `contact.added`, `contact.updated`, `contact.deleted` | A contact is created, changed or deleted |
| `configuration.added`, `configuration.updated`, `configuration.deleted` | A configuration is created, changed or deleted |

You don't register anything in ConnectWise yourself. When a published workflow wants one of these events, Huxley registers a callback in ConnectWise for that kind of record. The callback covers every record of that kind. When the last such workflow is unpublished, switched off or archived, Huxley removes the callback. To see what's registered, open the connection and choose **Setup**, then look under **Subscriptions**. In ConnectWise, Huxley's callbacks have descriptions starting with `Huxley:`.

Changes that Huxley's own API member makes don't fire events. A workflow that updates the ticket it was started for doesn't start itself again.

In the workflow, `trigger.payload` is what ConnectWise sent:

- `Action`: `added`, `updated` or `deleted`.
- `Type`: the kind of record.
- `ID`: the record's ID.
- `Entity`: the record itself, as text. Read it with `{{ trigger.payload.Entity | from_json }}`, or fetch the latest copy with `getServiceTicketsById` and the `ID`.

Use the trigger's **Filter** to narrow it down, such as `{{ (event.payload.Entity | from_json).board.name == "Help Desk" }}`.

ConnectWise signs each callback, and Huxley checks the signature before any workflow runs. ConnectWise gives up on a callback after three days of failed calls, so keep Huxley's public URL reachable. See [See what arrived](integrations.md#see-what-arrived) for the events Huxley received.

## Turn configurations into assets

1. **Run the sync once.** Go to **Engine → Workflows** and open *Sync ConnectWise configurations* (in the **Packs → ConnectWise Manage** folder). Switch on its schedule trigger, publish, and run it once. It fills the **ConnectWise configurations** dataset. Its **Which configurations** input takes a ConnectWise filter. The default, `activeFlag = true`, reads every active configuration. To sync only devices, use a filter such as `activeFlag = true and type/name in ("Managed Workstation", "Managed Server")`.
2. **Tell Huxley which client is which.** On each client organization, add a [variable](workflows.md) named `cwmanage_company_id` holding that client's company ID (the number, not the identifier) in ConnectWise.
3. **Add a mapping.** Go to **Settings → Asset Sync** and click **New Mapping**:
   - **Dataset:** *ConnectWise configurations*; **Source:** `cwmanage`.
   - **Match existing assets by (in order):** **Id in the source** from the `id` column, then **Serial number** from `serial`.
   - **Fill in from:** the name, serial number and manufacturer from their columns.
   - **Each asset belongs to:** **The organization whose variable matches a column**, with **Column** `company_id` and **Organization variable** `cwmanage_company_id`.
   - Click **Save**.
4. Click **Preview** beside the mapping to check what it would do, then **Sync Now**.

From then on, each hourly sync updates the assets too.

::: tip
If an RMM such as [ConnectWise Automate](cwautomate.md) or [ImmyBot](immybot.md) also syncs assets, let one of them create new assets. Give the other's mapping the same match keys with **Create assets for rows that match none** unticked, so each device stays one asset.
:::

## Technical details

**Actions**, by group:

- **Tickets:** `getServiceTickets`, `getServiceTicketsById`, `postServiceTickets`, `patchServiceTicketsById`, `deleteServiceTicketsById`, `getServiceTicketsByParentIdNotes` and `postServiceTicketsByParentIdNotes` (add a note: set `detailDescriptionFlag`, `internalAnalysisFlag` or `resolutionFlag`).
- **Companies:** `getCompanyCompanies`, `getCompanyCompaniesById`, `postCompanyCompanies`, `patchCompanyCompaniesById`.
- **Contacts:** `getCompanyContacts`, `getCompanyContactsById`, `postCompanyContacts`, `patchCompanyContactsById`.
- **Configurations:** `getCompanyConfigurations`, `getCompanyConfigurationsById`, `postCompanyConfigurations`, `patchCompanyConfigurationsById`.
- **Time:** `getTimeEntries`, `getTimeEntriesById`, `postTimeEntries`, `patchTimeEntriesById`, `deleteTimeEntriesById`.
- **Members:** `getSystemMembers`, `getSystemMembersById`.
- **Boards:** `getServiceBoards`, `getServiceBoardsById`, `getServiceBoardsByParentIdStatuses`, `getServiceBoardsByParentIdTypes`, `getServicePriorities`.
- **Callbacks:** `getSystemCallbacks`, `postSystemCallbacks`, `deleteSystemCallbacksById`. Huxley uses the last two for events.
- **System:** `getSystemInfo`.

**Filters.** List actions take ConnectWise's `conditions`, such as `board/name="Help Desk" and closedFlag=false` or `lastUpdated > [2026-01-01T00:00:00Z]`. Some also take `childConditions` and `customFieldConditions`, and all take `orderBy` and `fields`. Strings go in quotes and dates in square brackets, in UTC.

**Updates** use JSON Patch. The body is a list of changes, such as `[{ "op": "replace", "path": "status/id", "value": 12 }]`.

**Paging.** List actions page by `page` and `pageSize`, 1000 a page, until a short page. With `all_pages: true` or an **Each page** block on the step, Huxley follows them (see [Paging](workflows.md#paging)).

**Rate limit.** ConnectWise throttles integrations that send more than about 1,000 requests a minute. Huxley keeps each connection to 900 a minute.

**Authentication** is HTTP basic with the API member's keys (`companyId+publicKey:privateKey`). The ClientID goes in a `clientId` header on every call. In a [script](runners.md) given the connection as `CW`, these are `CW_USERNAME`, `CW_PASSWORD` and `CW_HEADER_CLIENTID`.

**Events** are ConnectWise callbacks registered with `POST /system/callbacks`, one per kind of record. Each one has `type` (`Ticket`, `Company`, `Contact` or `Configuration`), `level` `Owner` and `objectId` `1`. ConnectWise's developer guide says level `Owner` returns all records of the type, and that objectId "should be set to 1 when using a level of Owner". `isSelfSuppressedFlag` is on. Huxley checks the `x-content-signature` header with the signing key at the callback's `Metadata.key_url`, which must be on your ConnectWise host or a `myconnectwise.net` host. Callbacks carry no delivery ID, so a repeated callback isn't detected.

**The *Sync ConnectWise configurations* dataset columns:** `id`, `name`, `type`, `status`, `company_id`, `company_identifier`, `company_name`, `serial`, `model`, `manufacturer`, `tag`, `os`, `ip`, `mac`, `last_user`, `warranty_expires` and `active`. Each sync replaces the dataset's rows.

**The rest of ConnectWise's API.** The integration covers the operations MSP workflows use most. ConnectWise publishes its full API in its developer portal. [Import that spec](integrations.md#import-your-own-api) as a separate integration if you need the rest. Add `x-huxley-headers` to its security scheme for the ClientID (see [Writing packs](pack-authoring.md#headers-from-the-connection)).

**Where the details come from.** The integration follows ConnectWise PSA's REST API (3.0) and its developer guide. It's tested against a mock server, not a live ConnectWise.

# Assets

Assets are the things your clients have and you look after: workstations, servers, network devices, printers, SaaS tenants, licenses, domains and certificates. Huxley keeps each one's details, its warranties, the tickets about it, and how assets depend on each other, so you can see what breaks if one goes down.

**Who this is for:** technicians and dispatchers, account managers tracking warranties, and administrators who set up asset types and syncing.

**Before you start**

- The **Assets** module (`cmdb`) must be on (**Settings → Modules**). It's part of the *Service desk* preset.
- To see assets you need permission to view assets (`asset:read`). To add, change, relate and delete them, and print tags with new numbers, you need `asset:write`. Technicians have both.
- To change asset types and set up syncing you need permission to keep asset types (`cmdb:configure`).

## What an asset holds

Each asset belongs to a client (or to your MSP) and has:

- A **type**, such as Workstation or Domain, which brings its own fields: a server has its operating system and memory, a domain its registrar and expiry date.
- A **status**: **Planned**, **In stock**, **Active**, **In maintenance**, **Retired** or **Disposed**.
- **Used by** (a contact at the client) and **Site** (where it is).
- An **asset tag**: the number on its label.
- **Serial number**, **Hostname**, **Manufacturer**, **Model**, **Purchased on**, **Warranty ends on** and **Notes**.

## Find an asset

1. Go to **Clients → Assets**.
2. Type in the search box: it matches names, tags, serial numbers, hostnames, models and manufacturers.
3. Narrow the list with **Organization**, **Type**, **Status** and **Warranty** (**Ending in 30 Days** or **Ending in 90 Days**).

The list shows assets **In Use** (not retired or disposed) unless you pick a status. A client's own assets are also on its **Assets** tab.

<Screenshot alt="Clients → Assets: the search box, the Organization, Type, Status and Warranty filters, the Print Tags, Asset Types and New Asset buttons, and a table with Tag, Name, Type, Client, Status, Used By, Serial and Warranty Ends columns" />

## Add an asset

1. Go to **Clients → Assets** and click **New Asset** (or **New Asset** on a client's **Assets** tab).
2. Under **Whose asset is it?**, pick the client and click **Continue**.
3. Choose the **Type** and fill in the **Name** and the other fields. The type's own fields appear below.
4. Leave **Asset tag** empty to have one generated when you print its tag, or type the number already on its label.
5. Click **Add Asset**.

To change an asset later, open it, click **Edit**, and click **Save**. **Delete** removes it.

## Print asset tags

An asset tag is the number on the label stuck to the device. Each organization numbers its own: a generated tag is the organization's **Asset tag prefix** and the next number, such as `ACME-00042`.

1. On **Clients → Assets**, tick the assets you want labels for and click **Print Tags**. Or, on one asset's page, click **Print Tag**.
2. Choose:
   - **Labels:** a sheet for an office printer (Avery 5160, 5163, L7160, L7163, L7651) or one label a page for a label printer (Dymo 30252 and 30334, Brother DK-1201 and DK-22205, Zebra 2 × 1 in and 2.25 × 1.25 in). On a part-used sheet, set **Start at label** to the first free one.
   - **Code:** a **QR code (the asset's page)** that opens the asset in Huxley, a **Barcode (Code 128 of the tag)** for a handheld scanner, or **No code**.
   - **Logo:** **Our logo**, **The client's logo**, or **No logo**.
   - **Under the tag:** the asset's **Name**, **Client** and **Serial number**.
   - Whether to give assets without a tag the next number first.
3. Print the PDF at actual size (100%), not "fit to page".

To give one asset a tag without printing, click **Generate Tag** on its page. Huxley remembers your choices for next time.

<Screenshot alt="The Print Tags dialog: Labels set to Avery L7160 with Start at label, Code set to QR code, Logo set to Our logo, Under the tag with Name and Client ticked, and the option to give untagged assets the next number" />

## Warranties

An asset's **Warranties** card keeps its warranties: the manufacturer's, an extension, or a support contract. To record one:

1. Open the asset and find the **Warranties** card.
2. Choose the **Kind** (**Manufacturer**, **Extended**, **Support contract** or **Other**), and fill in the **Provider**, **Reference** (contract number or service tag), **Starts** and **Ends**.
3. Click **Add Warranty**.

The asset's **Warranty ends on** follows its latest warranty. With the built-in **Warranty reminders** pack (installed for you when the module is turned on), Huxley finds warranties ending within 60 days every morning and tells the client's account managers (or, without one, its administrators), and tells them again when a warranty has ended, so they can offer a renewal. To warn earlier or later, change the **Days ahead** input's default in its **Find warranties about to end** workflow (click **Start**, then **Inputs**); copy a workflow to open a renewal ticket instead. See [Packs](packs.md#built-in-packs).

## Relate assets and see the impact

Relationships say how assets depend on each other. Read them as "this asset … that one":

| Relationship | Example |
|---|---|
| runs on | The ERP VM runs on the hypervisor |
| depends on | The ERP app depends on the SQL server |
| hosts | The hypervisor hosts the VM |
| is licensed by | The workstation is licensed by the Microsoft 365 license |
| backs up | The NAS backs up the file server |
| connects to | The switch connects to the firewall |

To add one:

1. Open the asset and find **Relationships**.
2. Choose the **Relationship** and the other **Asset**, and click **Add**.

Assets can be related within one client, or between a client and your MSP.

- **If It Goes Down** lists everything affected if this asset fails: what runs on it, depends on it, or is hosted or licensed by it, then what depends on those, nearest first. Backups and network links don't carry impact, and retired or disposed assets are left out.
- **Dependency Map** draws the assets up to two relationships away. Arrows point at what's depended on. Click an asset to open it. A map shows at most 150 assets.

<Screenshot alt="An asset's page for a hypervisor: the Details card, the Relationships card listing VMs it hosts, the If it goes down card listing affected assets, and the Dependency map with arrows" />

## Assets on tickets

With the service desk on, a ticket has an **Assets** card:

- **Linked assets:** what the ticket is about. Remove one with its cross.
- **The requester's assets:** what the ticket's requester uses, ready to link.
- **Find an asset to link:** search for any of the client's (or your MSP's) assets.

Linking needs permission to work the ticket (`ticket:write`) and to see the asset. An asset's page lists its **Tickets**, newest first.

## For administrators

### Asset types

Huxley comes with Workstation, Server, Switch, Router, Firewall, Access Point, Other Network Device, Printer, UPS, NAS, Camera, VoIP Phone, IoT Device, Mobile Device, SaaS Tenant, License, Domain, Certificate, Application, Unidentified Device and Other. Each type has an icon that lists and maps show. The network types (Switch to Unidentified Device) are the ones [network discovery](discovery.md) suggests for devices it finds. Devices it finds wait under **Assets → Discovery** for you to approve, merge or ignore; assets it knows show a **Network** card.

1. Go to **Clients → Assets** and click **Asset Types** (needs `cmdb:configure`).
2. Click **New Type**, or **Edit** on an existing one.
3. Add **Fields**: each has a **Label**, a **Kind** (**Text**, **Long text**, **Number**, **Yes / no**, **Date**, **Choice**, **Choices**, **URL** or **Email**) and can be required. For a choice, give **Options** one a line, or `value | Label` to set the stored value.
4. Click **Save**.

Built-in types (marked **Built in**) can have fields added but can't be removed. Your own types can be archived. Renaming a field keeps its stored key, so existing values stay.

### Asset tag prefix

The prefix is an organization setting, **Asset tag prefix** (`ASSET` by default). Set it at your MSP for everyone, or per client: **Settings → Organizations**, pick the organization, then **Organization Settings**. A number is never handed out twice, even after a tag is cleared, and numbers typed in by hand are skipped.

### Syncing from datasets

Assets can be kept in step with another system, such as an RMM's devices or Microsoft 365 tenants, through a [dataset](datasets.md) and a mapping under **Settings → Asset Sync** (`cmdb:configure`).

1. Click **New Mapping** and give it a **Name**, the **Dataset** and a **Source** (a short name such as `rmm`).
2. Under **Match existing assets by (in order)**, add the match keys: the id in the source, serial number, hostname or name, each read from a **Column**. The first key that finds exactly one asset wins; a row that matches more than one is skipped.
3. Under **Fill in from**, map columns to the asset's fields and the type's own fields. Empty values never clear anything.
4. Choose **When a value was changed by hand**: keep it, or replace it with the source's.
5. Choose whether **New assets are** created, and of which type, for rows that match nothing.
6. Choose what **Each asset belongs to**: the organization the row was written for, or the organization whose **Organization variable** (for example `automate_client_id`, set on each client) matches a column. Rows that match no organization, or more than one, are skipped.
7. Click **Save**, then **Preview** to see what would change, and **Sync Now** to run it.

Both report rows created, updated, unchanged and skipped, with the first problems. To sync on a schedule, add a `core.asset.sync` step after the step that fills the dataset.

Devices running the [Huxley Agent](agents.md#inventory) are another source, `huxley_agent`, kept in step automatically. Each synced field is marked with its source on the asset's page.

## Technical details

### Permissions

| Permission | Allows |
|---|---|
| `asset:read` | Seeing assets, their relationships and impact |
| `asset:write` | Adding, changing, relating and deleting assets |
| `cmdb:configure` | Keeping asset types and their fields, and asset sync (instance-wide) |

Technicians have `asset:read` and `asset:write`; the Read-only role has `asset:read`.

### Labels

Label text is set in Noto Sans, embedded in the PDF, so Polish, Greek or Cyrillic names print as written; lines too long are cut with `...`. A Code 128 barcode carries only ASCII: other characters become `?` in the barcode, not in the printed tag. PNG and JPEG logos print; other formats are left off.

### Sync rules

Each asset field remembers where its value came from: `manual`, or the source name. The id in the source is kept as `externalIds.<source>`. With `dataset: <key>`, the `core.asset.sync` step runs every mapping on that dataset that's on.

### Events

- `asset.warranty_expiring` and `asset.warranty_expired` carry the asset's `name` and the warranty's `warrantyId`, `kind`, `provider`, `reference`, `endsOn`, `daysLeft` and `link`. `asset.warranty_expiring` is raised by a workflow's `core.asset.expiring_warranties`, which says how many days ahead; `asset.warranty_expired` is checked hourly. Changing the end date re-arms both; retired and disposed assets aren't announced. A vendor lookup workflow records what it finds with `core.asset.set_warranty`.
- `asset.sync_completed` follows each sync with its result.
- `asset.created`, `asset.updated` (with `change.source` and `change.fields` when a sync changed it), `asset.status_changed` (with `change.from` and `change.to`) and `asset.deleted` carry the asset's `name`, `type`, `status`, `assetTag`, `serialNumber`, `hostname` and the `actorId`.

### API

| Endpoint | |
|---|---|
| `GET /api/v1/assets?q=…&orgId=…&typeId=…&status=…&inUse=true` | Assets you can see, with `total` |
| `POST /api/v1/assets`, `GET`, `PUT`, `DELETE /api/v1/assets/{id}` | Add, read with relationships, replace (send the `version` you read), delete |
| `POST /api/v1/assets/{id}/relationships`, `DELETE /api/v1/asset-relationships/{id}` | Relate (`kind`, `toId`), unrelate |
| `GET /api/v1/assets/{id}/impact?depth=…` | What breaks if it goes down |
| `GET /api/v1/assets/{id}/map?depth=…` | Its dependency map: `{ nodes, edges, truncated }` |
| `GET /api/v1/assets/{id}/tickets` | The tickets it's linked to |
| `GET`, `POST /api/v1/tickets/{id}/assets`, `DELETE …/assets/{assetId}` | A ticket's assets and the requester's; link, unlink |
| `POST /api/v1/assets/{id}/tag` | Give it the next tag (unless it has one) |
| `GET /api/v1/asset-labels/formats` | Label formats, with their sizes in points |
| `POST /api/v1/asset-labels` | Labels as a PDF: `assetIds`, `format`, `code` (`qr`, `code128`, `none`), `logo` (`none`, `provider`, `client`), `fields` (`name`, `client`, `serial`), `start`, `generateTags` |
| `GET`, `POST /api/v1/asset-types`, `PUT`, `DELETE /api/v1/asset-types/{id}` | Types and their fields |
| `GET`, `POST /api/v1/asset-mappings`, `PUT`, `DELETE /api/v1/asset-mappings/{id}` | Dataset-to-asset mappings |
| `POST /api/v1/asset-mappings/{id}/run?preview=true` | Run a mapping now, or preview it |
| `GET`, `POST /api/v1/assets/{id}/warranties`, `PUT`, `DELETE /api/v1/asset-warranties/{id}` | An asset's warranties |

See the [API reference](https://docs.usehuxley.io/api/reference/) for the full details.

# Clients and contacts

This is where you keep the companies you work with and the people at them: each client's details, its sites and opening hours, its contacts, and who at your MSP looks after it. A client's page is also where its assets, documentation, passwords and agreements come together.

**Who this is for:** technicians, dispatchers and account managers, and administrators who set up account team roles.

**Before you start**

- The **Clients and contacts** module (`crm`) must be on (**Settings → Modules**). The service desk turns it on with itself.
- To look at clients and contacts you need permission to view company details (`crm:read`). To add or change contacts and sites, edit company details and set account teams, you need `crm:manage`. Technicians have both.
- To add a new client you need permission to create organizations (`org:create`), usually an administrator.

## How clients are organized

In Huxley every client is an **organization** below your MSP. Everything on this page belongs to one: its details, sites and contacts are seen by the people who can see that organization.

- **Clients → Clients** lists your client organizations.
- **Clients → Providers** lists the provider organizations you can see: your MSP (and, if you have them, other providers under it).

Both open the same kind of page. A client's page adds its **Account Team**, agreements, portal and health; a provider's page adds **Users**, the people and teams that hold a role there.

<Screenshot alt="The Clients list: the search box, Status and Relationship filters, and a table with Name, Relationship, Status, Contacts and Sites columns, with the Add Client button at the top right" />

## Find a client

1. Go to **Clients → Clients**.
2. Type in **Search by name**, or narrow the list with the **Status** and **Relationship** filters.
3. Click the client's name to open its page.

### List or cards

**List** and **Cards** at the top right switch how the clients (or providers) are shown. Cards show each one's initials, name, status, relationship, website, phone, and how many contacts and sites it has; click a card to open its page. If you can see tickets there (`ticket:read`, with the **Service Desk** module), cards also show its open tickets (not resolved or closed), and the list has an **Open Tickets** column. Without ticket access no count is shown. Search and the filters work the same in both.

Huxley remembers your choice for you, on any browser, and separately for **Clients** and **Providers**.

You can also press `Ctrl+K` and type the client's name: see [Search and shortcuts](search.md).

## Add a client

1. Go to **Clients → Clients** and click **Add Client**.
2. Type the **Name**.
3. If you can create organizations in more than one place, choose where it goes in **Under**: usually your MSP.
4. Click **Add Client**.

Huxley opens the new client's page. Fill in its details, sites and contacts from there. **Clients → Providers → Add Provider** works the same way for a provider organization.

## The client page

A client's page has a header with its name, status and relationship, and its website, phone and primary site. If you can use the assistant, **Ask the Assistant** opens it with this client as context. Below are tabs; you only see the ones for modules that are on and that you're allowed to use:

| Tab | What's on it |
|---|---|
| **Overview** | Client widgets, [health](health.md), suggested Actions, **Company Details**, the **Account Team** and sub-organizations |
| **Contacts** | The people at the client |
| **Sites** | Its locations and opening hours |
| **Assets** | Its [assets](assets.md) |
| **Documentation** | Its [knowledge base articles](knowledge.md#client-documentation) |
| **Passwords** | Its [credential vault](vault.md) |
| **Agreements** | Its [agreements](agreements.md) |
| **Compliance** | Its [compliance programs](compliance.md) |
| **Portal** | Who can sign in to the [client portal](portal.md) |

The numbers next to tab names count what's on each tab.

<Screenshot alt="A client's page on the Overview tab: the header with name, Active status badge and Client relationship badge, the row of tabs (Overview, Contacts, Sites, Assets, Documentation, Passwords, Agreements, Portal), the health card and the Company details card" />

## Edit company details

1. Open the client and stay on **Overview**.
2. In **Company Details**, change what you need:
   - **Relationship:** **Client**, **Prospect**, **Vendor** or **Partner**.
   - **Status:** **Active**, **Onboarding**, **Offboarding** or **Inactive**.
   - **Website**, **Phone** and **Notes**.
3. Click **Save Details**.

## Account teams

A client's **account team** records who at your MSP looks after it, and in what role: for example Account Manager, Primary Technician, Backup Technician, vCIO or vCISO. One person can hold several roles at a client, and a role can have several people.

1. Open the client's **Overview**.
2. In **Account Team**, choose someone in **Person** and their **Role**.
3. Click **Add to Team**.

To take someone off, click the cross next to their name and role.

Workflows can notify a client's account team by role: `account_team:Account Manager` in a **Notify** step's **To** (see [Workflows](workflows.md#step-settings-and-outputs)). The built-in client health, NPS and sentiment packs tell the client's account managers this way, and fall back to your administrators when the client has none.

::: tip
An account team is for knowing who to ask. It doesn't give anyone access: what people can see still comes from their roles, and tickets still go to queues.
:::

## Add a contact

1. Open the client and go to the **Contacts** tab.
2. Click **Add Contact**.
3. Fill in **First name**, **Last name**, **Email**, **Phone** and **Job title**.
4. Click **Add Contact**.

Search the tab with **Name or email**. A contact whose main company is elsewhere shows **Also at** and that company's name.

## Edit a contact

Click a contact's name to open their page.

- **Details:** names, **Email**, **Phone**, **Mobile**, **Job title**, **Site**, and **Entra ID object id**, which matches them to their Microsoft 365 account. Click **Save Contact**.
- **Companies:** a contact can work for several companies, each with its own job title. Pick one in **Add a company**, mark which is **Primary**, and click **Save Companies**. The primary company is the one they belong to: only people who can see it can see the contact. Moving a contact between companies needs `crm:manage` at every company involved.
- **Custom fields:** any fields your administrators defined. Click **Save Fields**.
- **Archive Contact** removes them from lists. Archived contacts stay on the tickets they raised.

<Screenshot alt="A contact's page: the Details card with name, email, phone, mobile, site and Entra ID object id fields and Save Contact, and the Companies card listing two companies with job titles and the Primary marker" />

## Add a site

Sites are a client's locations. A site's opening hours and timezone drive SLA business hours for that client (see [Service desk](servicedesk.md)).

1. Open the client and go to the **Sites** tab.
2. Click **Add Site**.
3. Fill in the **Name**, **Address**, **City**, **Region**, **Postal code**, **Country** (two letters, such as `GB`), **Phone** and **Timezone**.
4. Set the opening hours for each day. Leave a day empty when the site is closed.
5. Click **Save Site**.

The first site you add becomes the **primary** site. Use the pencil on a site to edit it, and archive a site you no longer use: contacts who were at it keep it.

## For administrators

### Account team roles

Keep the list of roles under **Settings → Account Team Roles**. This needs permission to keep account team roles (`crm:configure`).

1. Click **New Role**, type a **Name** and click **Save**.
2. To stop a role being offered, archive it. People who already hold it keep it until they're taken off.

The [Advisory](advisory.md#client-profiles) module reads a client's vCIOs, vCISOs and account managers from the account team, by those role names. Renaming one of those roles takes its people out of advisory.

### Custom fields and tags

Contacts, sites and companies take custom fields and tags, set up under **Settings → Fields** and **Settings → Tags**.

## Technical details

### Permissions

| Permission | Allows |
|---|---|
| `crm:read` | Viewing company details, contacts and sites |
| `crm:manage` | Creating and changing contacts and sites, editing company details, and setting account teams |
| `crm:configure` | Keeping the list of account team roles (instance-wide) |

Technicians have `crm:read` and `crm:manage`, administrators all three, and the Read-only role has `crm:read`.

### Data

- **Opening hours** are kept per weekday, for example `"mon": [["09:00", "12:30"], ["13:30", "17:00"]]`. A missing day is closed.
- **External ids** on a contact, such as `{"entra": "…"}`, match them to other systems.
- Changes are audited and emit events that workflows can start from: `contact.created`, `contact.updated`, `contact.archived`, `site.*`, `company.updated`, and `account_team.added` and `account_team.removed`.

### In workflows

Four steps work with these records. They act on the run's organization and those below it, won't store secrets, and fail with `module_disabled` where the module is off.

```yaml
- id: person
  type: core.contact.upsert
  with:
    org_id: "{{ inputs.client }}"
    match: entra
    first_name: "{{ item.givenName }}"
    last_name: "{{ item.surname }}"
    email: "{{ item.mail }}"
    job_title: "{{ item.jobTitle }}"
    external_ids: { entra: "{{ item.id }}" }
- id: onboarded
  type: core.company.update
  with: { org_id: "{{ inputs.client }}", status: active }
```

| Step | Does |
|---|---|
| `core.contact.find` | Finds contacts by `email` and/or `external_id` |
| `core.contact.upsert` | Updates the matching contact (by email or an external id), or adds one. Fields left out keep their values. |
| `core.company.get` | Company details, sites and account team (`steps.x.output.team[]`: `roleName`, `userId`, `userName`, `userEmail`) |
| `core.company.update` | Changes the company details given; `null` clears `website`, `phone` or `notes` |

Their outputs are the same objects the API returns, so their fields are in camelCase (`steps.person.output.contact.lastName`), while their inputs are in snake_case.

### API

| | |
|---|---|
| `GET /api/v1/companies` | Companies you can see (`search`; `kind=client` or `kind=provider`; or `providers=true` for both) |
| `GET`/`PUT /api/v1/orgs/{id}/company` | Company details. `PUT` takes the `version` you read (0 the first time). |
| `GET`/`POST /api/v1/orgs/{id}/sites` | An organization's sites |
| `GET`/`PUT`/`DELETE /api/v1/sites/{id}` | A site (`DELETE` archives it) |
| `GET`/`POST /api/v1/orgs/{id}/contacts` | Contacts at an organization (`search`, `includeArchived`, `limit`, `offset`) |
| `GET`/`PUT`/`DELETE /api/v1/contacts/{id}` | A contact (`DELETE` archives it) |
| `PUT /api/v1/contacts/{id}/companies` | `{ version, companies: [{ orgId, jobTitle, isPrimary }] }` |
| `GET`/`POST /api/v1/orgs/{id}/account-team` | A client's account team; `POST { userId, roleId }` |
| `DELETE /api/v1/account-team/{id}` | Takes someone off the team in one role |
| `GET`/`POST /api/v1/account-team-roles`, `PUT`/`DELETE /api/v1/account-team-roles/{id}` | The roles (`DELETE` archives) |

See the [API reference](https://docs.usehuxley.io/api/reference/) for the full details.

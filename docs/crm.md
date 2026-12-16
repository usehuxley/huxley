# Clients and contacts

The **Clients and contacts** module (`crm`) adds company details, sites and contacts to your organizations. Client organizations *are* your companies: everything here belongs to one, and is visible to the people who can see that organization.

Turn it on under **Settings → Modules**. A provider organization can turn it off for itself and its clients. With it off, nothing here exists for them, and the rest of Huxley is unchanged.

## Clients and providers

**Clients** lists the client organizations you can see, and **Providers** the provider organizations (yours, the root, among them). Each has the same page: company details, contacts and sites, and the other modules' records (assets, documentation, passwords, compliance). A client's page adds its agreements, portal and health; a provider's adds its **Users**, the people and teams that hold a role there (managed under **Settings → Users**). A link to a client's page that turns out to be a provider opens the provider's page.

## Company details

Each organization has a few company details:

- **Relationship:** client, vendor, partner or prospect.
- **Status:** active, inactive, onboarding or offboarding.
- **Contact details and notes:** website, phone and notes.

## Account teams

A client's **account team** says who at your end looks after it, and as what: Account Manager, Primary Technician, Backup Technician, vCIO, vCISO, or a role of your own. One person can hold several roles at a client, and a role can have several people. Set it in the **Account Team** card on the client's Overview (with `crm:manage`); keep the list of roles under **Settings → Account Team Roles** (with `crm:configure`). Archiving a role stops it being offered; the people holding it keep it until they're taken off. The advisory module reads a client's vCIOs, vCISOs and account managers from here, by those role names (see [Advisory](advisory.md#client-profiles)); renaming one of those roles takes its people out of advisory.

An account team grants nothing: what people can see and do still comes from their role assignments, and tickets still go to queues and their members. It's for knowing who to ask, and for workflows: `core.company.get` returns the team, and changes emit `account_team.added` and `account_team.removed`.

## Sites

A company's locations: a name, a postal address, a **timezone** and **opening hours** per weekday (for example `"mon": [["09:00", "12:30"], ["13:30", "17:00"]]`, where a missing day is closed). One site is the company's primary site, and its first site is primary automatically. Archived sites stay on the contacts that were at them.

## Contacts

The people at your companies: names, email, phone and mobile, a site, and identities elsewhere, such as their Entra ID object id (`{"entra": "…"}`), for matching them later.

- **Several companies:** a contact can belong to several companies, each with its own job title. One is the **primary** company: the contact belongs to it, and only people who can see that company can see the contact, even where it's listed at another.
- **Changing companies:** this needs `crm:manage` at every company involved, before and after the change.
- **Custom fields and tags:** contacts and sites take them like organizations do (**Settings → Custom fields**).
- **History:** changes are audited, and emit events (`contact.created`, `contact.updated`, `contact.archived`, `site.*`, `company.updated`) that workflows can be triggered by.

## In workflows

Four steps work with these records. Like the dataset steps, they act on the run's organization and those below it, they won't store secrets, and they fail with `module_disabled` where the module is off.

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
| `core.company.update` | Changes the company details given |

Their outputs are the same objects the API returns, so their fields are in camelCase (`steps.person.output.contact.lastName`), while their inputs, like every step's, are in snake_case.

## Permissions

| Permission | Allows |
|---|---|
| `crm:read` | Viewing company details, contacts and sites |
| `crm:manage` | Creating and changing contacts and sites, editing company details, and setting account teams |
| `crm:configure` | Keeping the list of account team roles (instance-wide) |

Technicians have `crm:read` and `crm:manage`, administrators all three, and the Read-only role has `crm:read`.

## The API

| | |
|---|---|
| `GET /api/v1/companies` | Companies you can see (`search`; `kind=client` or `kind=provider`, the root among providers; or `providers=true` for both) |
| `GET`/`PUT /api/v1/orgs/{id}/company` | Company details. `PUT` takes the `version` you read (0 the first time). |
| `GET`/`POST /api/v1/orgs/{id}/sites` | An organization's sites |
| `GET`/`PUT`/`DELETE /api/v1/sites/{id}` | A site (`DELETE` archives it) |
| `GET`/`POST /api/v1/orgs/{id}/contacts` | Contacts at an organization (`search`, `includeArchived`, `limit`, `offset`) |
| `GET`/`PUT`/`DELETE /api/v1/contacts/{id}` | A contact (`DELETE` archives it) |
| `PUT /api/v1/contacts/{id}/companies` | `{ version, companies: [{ orgId, jobTitle, isPrimary }] }` |
| `GET`/`POST /api/v1/orgs/{id}/account-team` | A client's account team; `POST { userId, roleId }` |
| `DELETE /api/v1/account-team/{id}` | Takes someone off the team in one role |
| `GET`/`POST /api/v1/account-team-roles`, `PUT`/`DELETE /api/v1/account-team-roles/{id}` | The roles (`DELETE` archives) |

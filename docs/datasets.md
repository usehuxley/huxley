# Datasets

A dataset is a table of data kept inside Huxley, such as "Microsoft 365 users for every client" or "Each client's licence counts". Workflows, forms and reports can read it straight away, without calling another system's API every time. A dataset can fill itself on a schedule from an [integration](integrations.md).

**Who this is for:** automation builders who keep data in Huxley for workflows, forms and reports. Instance administrators also use the [SQL console](#query-datasets-with-sql).

**Before you start:**

- To see datasets and their rows you need permission to view datasets (`dataset:read`). Technicians and the Read-only role have it.
- To create datasets, change them or write rows you need permission to create and change datasets (`dataset:manage`).
- Setting up a sync also needs permission to see connections (`connection:read`).
- The SQL console needs the instance permission to run read-only SQL over every organization's dataset rows (`platform:datasets:sql`).

## How datasets work

- **Columns.** A dataset has named columns, each with a type: `text`, `integer`, `number`, `boolean`, `timestamp`, `date`, `json` or `uuid`.
- **Key columns** identify a row within an organization, such as a user's `upn`. Writing a row whose key already exists updates it instead of adding a second one.
- **Rows belong to organizations.** Every row belongs to the dataset's organization or one below it, so one dataset at your MSP can hold every client's rows. People only see rows of the organizations they work in; a client's users see only that client's rows. The database enforces this, not just the app.

## Find a dataset

1. Go to **Engine → Datasets**.
2. Search, or filter by **Source** (**Made here** or **Built-in**) and **Updated**.
3. Click a dataset to see its rows.

Each row of the list shows the dataset's **Key**, how many **Columns** it has (and its key columns), and when it was **Updated**.

<Screenshot alt="Engine → Datasets list with the Source and Updated filters, a few datasets showing their key, column count with key columns, and Updated time, and the New Dataset button" />

## Create a dataset

1. Go to **Engine → Datasets** and click **New Dataset**.
2. Type a **Name**. The **Key** is made from it; workflows and forms refer to the dataset by its key, and it can't change later.
3. Choose the **Organization** that owns it (and optionally a **Project**).
4. Under **Columns**, type each column's name (lowercase letters, digits and underscores), pick its **Type**, and tick **Key** for the columns that identify a row. **Add Column** adds another.
5. Click **Create**.

## Change the columns

You need permission to manage datasets (`dataset:manage`).

1. Open the dataset.
2. In the **Columns** card, change what you need:
   - Type over a column's name to **rename** it. Its values stay.
   - Pick another **Type** to convert its values.
   - Tick or clear **Key** to change which columns identify a row.
   - **Remove** drops a column, and **Add Column** adds an empty one.
3. Click **Save Columns**. **Undo Changes** puts the columns back as they were saved.

If you removed a column or changed a type, Huxley asks you to confirm first: removing a column deletes its values in every organization's rows, and can't be undone. If any value doesn't convert to the new type (say `"many"` to `integer`), the change is refused, nothing changes, and you see why. Workflows, syncs, forms and reports that use a renamed or removed column need changing too.

Built-in datasets can't be changed here. You can also change columns through the [API](#api) or [git sync](git-sync.md).

## Look at the rows

A dataset's page lists its **Rows** a page at a time, with each row's **Organization** and when it was **Synced**.

To narrow them down, pick a **Column** and the value it **Equals**, and/or an **Organization**, then click **Filter**.

<Screenshot alt="A dataset's page: its name and key with column badges (key columns highlighted), the Rows card with the Column, Equals and Organization filters, and a table of rows with Organization and Synced columns, then the Sync card below" />

## Add rows by hand

1. On the dataset's page, find **Add rows**.
2. Pick the **Organization** the rows belong to.
3. Type the rows as a JSON object (one row) or list (several), for example `[{ "upn": "ann@contoso.com", "name": "Ann" }]`.
4. Click **Write Rows**. Rows whose key already exists are updated.

## Keep a dataset in sync with an integration

A dataset can refresh itself from an integration's list action, for example every client's Microsoft 365 users each night.

1. On the dataset's page, find **Sync**.
2. In **Sync settings**, type the settings as JSON (see [Sync settings](#sync-settings) for every option):

   ```json
   {
     "action": "msgraph/listUsers",
     "map": { "upn": "userPrincipalName", "name": "displayName", "department": "department" },
     "mode": "replace",
     "orgs": "clients",
     "schedule": { "cron": "0 2 * * *" }
   }
   ```

3. Click **Save Sync**. The card shows when it runs **Next** and ran **last**.
4. To run it straight away, click **Sync Now**.

To stop syncing, empty the settings and click **Save Sync**.

Each sync is a workflow run in each organization it fills, so you can follow it (and see why it failed) under **Engine → Runs**.

<Video title="Syncing a dataset from Microsoft 365" summary="60s: create an m365-users dataset with upn as key, paste sync settings for msgraph/listUsers for every client, Save Sync, Sync Now, follow the runs under Runs, then see the rows with each client's organization" />

## Use a dataset

- **In a workflow:** the **Query a dataset** step reads rows and **Write to a dataset** adds or updates them. For one row, `lookup()` reads it inside any expression. See [In workflows](#in-workflows) and [Looking up one row](#looking-up-one-row).
- **In a form:** a **Choice** field can take its choices from a dataset's rows. See [In forms](#in-forms).
- **In reports:** datasets can be reported on like other data. See [Reports](reports.md).

## Query datasets with SQL

Instance administrators can run read-only SQL over every organization's dataset rows.

1. Go to **Engine → SQL Console** (also linked from the Datasets page).
2. Type a `SELECT` in **Query** and click **Run**. The **Tables** list shows each dataset's table name (`ds_…`) and columns; click one to copy its name.

The console needs setting up by whoever runs the server first: see [Set up the SQL console](#set-up-the-sql-console).

## Reference

This section is for automation builders and administrators.

### In workflows

```yaml
- id: users
  type: dataset.query
  with: { dataset: m365-users, filters: { licensed: true }, order_by: upn }
- id: save
  type: dataset.upsert
  with: { dataset: m365-users, rows: "{{ steps.fetch.output.body.value }}" }
```

A run reads and writes the rows of its own organization and those below it:

- A workflow at your MSP can read every client's rows, and write rows for any client with `org_id`.
- A client's workflow sees only that client's rows.

`dataset.upsert` refuses rows containing secrets. See [Workflows](workflows.md) for the steps' other settings.

### Looking up one row

`lookup()` reads a dataset inside any expression, with no extra step:

```yaml
- id: greet
  type: transform
  if: "{{ lookup('m365-users', upn=inputs.email) is not none }}"
  output: "Hello {{ lookup('m365-users', upn=inputs.email).display_name }}"
```

- It returns the first row whose columns equal every value given, or `none`.
- It reads the same rows `dataset.query` would.
- **The first answer is kept.** Within one run, each `lookup()` gives the same answer every time, even if the row changes while the run waits or after it resumes, so a replayed run never takes a different path. To read a row as it is now, use a **Query a dataset** step.
- Looking up a dataset that doesn't exist fails the step. Create the dataset, then resume the run.
- It works only while a workflow runs. **Preview with the Last Run** in the editor shows the answers that run recorded.

### In forms

A **Choice** or **Multiple choice** field's choices can come from a dataset's rows: those of the organization the form is filled in for, and those below it. In the form's YAML:

```json
"ui": { "who": { "options_from": {
    "dataset": "m365-users", "filters": { "licensed": true }, "value": "upn", "label": "name" } } }
```

`value` (required) and `label` are columns. Submitted answers are checked against the choices. See [Forms](forms.md).

### Sync settings

| Setting | Meaning |
|---|---|
| `action` | The integration's list action, `<integration>/<action>` |
| `map` | Each column, and the path of its value in each item |
| `mode` | `replace` (default): replace each organization's rows with what was fetched. `upsert`: add and update rows by the key, never remove any |
| `orgs` | `own` (default), `clients` (every client below the dataset's organization) or `all` (the organization and everything below it) |
| `schedule` | `{ "cron": "…" }` (with an optional `timezone`; default the organization's) or `{ "interval": … }`. Without one, it syncs only when started |
| `connection`, `with` | Optional: the connection, and the action's inputs |
| `maxPages` | Pages to follow, default 20, at most 100 |

Each sync is a run with trigger `dataset_sync` in each target organization. It calls the action, following every page (the action's paging is set in the integration's overlay), and writes the items. It uses the integration's rate limits and each organization's own connection and variables, so for `orgs: clients` every client is fetched from its own tenant. With `replace`, if there are more pages than `maxPages`, the sync fails and replaces nothing, rather than deleting rows it didn't fetch.

### API

| | |
|---|---|
| `GET /api/v1/datasets` | The datasets you can see |
| `POST /api/v1/datasets` | `{ orgId, dataset: { key, name, columns, primaryKey } }` |
| `GET`, `PUT`, `DELETE /api/v1/datasets/{id}` | Read, change (migrating the table) or delete it and its rows. `PUT` takes `{ dataset, renames: { old: new } }`: renamed columns keep their values, columns left out are dropped, new ones are added empty |
| `POST /api/v1/datasets/{id}/rows` | `{ orgId, rows: [ … ], replace }`: add or update rows, or with `replace: true` replace all of that organization's rows |
| `POST /api/v1/datasets/{id}/rows/query` | `{ filters: { column: value }, orgId, orderBy: "-column", limit, offset }`: matching rows and the total |
| `POST /api/v1/datasets/{id}/rows/delete` | `{ filters, orgId }`: delete matching rows |
| `GET`, `PUT /api/v1/datasets/{id}/sync` | Its sync settings, next and last run; `{ "sync": null }` stops it |
| `POST /api/v1/datasets/{id}/sync/run` | Sync now: one run per target organization |
| `POST /api/v1/datasets/sql` | `{ query }`: the SQL console |

Values are checked against their column types. A write holds at most 10,000 rows, and a query returns at most 1,000. Column names starting with `_` are reserved. Creating, changing and deleting datasets is audited. See the [API reference](https://docs.usehuxley.io/api/reference/).

### SQL console limits

- One `SELECT` (or `WITH … SELECT`) at a time.
- At most 5 seconds and 1,000 rows.
- Only the `datasets` schema, whose tables are named `ds_<id>` with the dataset's columns plus `_org_id` and `_synced_at`.
- Every query, including failed ones, is audited (`dataset.sql_run`).

### Set up the SQL console

The console runs on **its own database login**, which can read dataset tables and nothing else. It isn't available until you create one and set `datasets.console_url`:

```sql
CREATE ROLE huxley_console LOGIN PASSWORD '…';
GRANT huxley_datasets_reader TO huxley_console;
```

```toml
[datasets]
console_url = "postgres://huxley_console:…@db:5432/huxley"
```

Queries on Huxley's own connection could switch roles with `set_config('role', …)`; on the console's login there's nothing to switch to. Huxley refuses to start if that login is a superuser, can bypass row security, or belongs to any role besides `huxley_datasets_reader`. Queries also run in a read-only transaction, as a single subquery.

### How it's stored

Each dataset's rows live in their own table, `datasets.ds_<id>`. The database creates and migrates the table from the stored definition, which it checks again itself; the app never sends table definitions as SQL.

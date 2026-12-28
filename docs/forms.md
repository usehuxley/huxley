# Forms

A form is a set of questions people answer to start a workflow. Someone fills it in, and Huxley passes their answers to every workflow that listens for that form. Use forms for requests such as "New starter", "Reset MFA" or "Laptop request", so the person asking gives the workflow exactly what it needs.

**Who this is for:** automation builders who create forms, and technicians who fill them in. Forms can also be offered to your clients' contacts in the [client portal](portal.md) and through public links.

**Before you start:**

- To fill in forms you need permission to fill in forms (`form:submit`). Technicians usually have it.
- To create, change, publish, archive or delete forms you need permission to create and change forms (`form:manage`).
- A form only does something once a [workflow](workflows.md) has a form trigger for it. You can build the form first and the workflow after.

## How forms work

- **Fields** are the questions: text, numbers, dates, choices and so on. **Layout** items (headers, dividers and callouts) sit between them and ask nothing.
- **Drafts and versions.** Your changes to the fields are a **draft** until you publish them. People always fill in the latest **published version**, so you can work on a form without disturbing anyone. A new form can't be filled in until its first version is published.
- **Where it's offered.** Every form can be filled in from **Engine → Forms**. You can also offer it as an **Action** on a client, contact or ticket page, in the client portal, or through a public link.
- **What happens on submit.** Huxley checks the answers, then starts every published workflow in the form's organization that has a trigger for the form. Each submission is kept with the runs it started.

## Fill in a form

1. Go to **Engine → Forms**.
2. Click the form's name.
3. If you look after more than one organization, choose who it's **For**: your own organization or a client below it.
4. Answer the questions and click **Submit**.

Huxley shows the workflow runs it started, or says **Saved. No workflows are listening for this form yet.** if none are set up. If an answer is wrong, the problem is shown next to its field.

You can filter the list with **Shown In** (**Client portal**, **Actions on records**, **Staff only**) and **Status** (**Active**, **Archived**).

<Screenshot alt="Engine → Forms list showing the System and Packs folders first, then forms with their Version, Shown in (Portal and Action on chips) and Updated columns, and the New Form button at the top right" />

## Create a form

1. Go to **Engine → Forms** and click **New Form**.
2. Type a **Name**. The **Key** is made from it as you type; it's how workflows and packs refer to the form, so change it now if you want a different one.
3. If you work in several organizations, choose the **Organization** that owns the form. Clients below it can use it too.
4. Optionally pick a **Project** to put it in (see [Engine projects](engine-projects.md)).
5. Click **Create**. The form opens in the designer.

## Design the form

The designer shows the form on a canvas as people will see it, with a side panel on the right.

- **Add a field.** Click **Add a Field** at the bottom of the canvas, or the **+** between two fields. Pick a type from **What goes here?**.
- **Change a field.** Click it. The side panel shows its **Label**, **Type**, whether it's required, **Help** (shown under it), **Placeholder** (shown inside it until it's filled in), and its choices or limits.
- **Move a field.** Drag it by its handle, or use **Move Up** and **Move Down** in its tools. Its tools also **Duplicate** and **Remove** it.
- **Form settings.** Click the form's title on the canvas (or press `Esc`) to see the form's **Details** and any fields that need fixing.

Each field has a **Name in workflows**. It's made from the label until you change it, and uses lowercase letters, digits and underscores. A workflow reads the answer as `inputs.<name>`, for example `inputs.start_date`.

The field types are:

| Group | Types |
|---|---|
| **Text** | **Text**, **Long text**, **Email**, **Phone number**, **URL**, **Secret** (a password or PIN) |
| **Numbers** | **Number**, **Whole number**, **Slider** |
| **Dates and times** | **Date**, **Date and time**, **Time** |
| **Choices** | **Checkbox**, **Switch**, **Choice** (one of a list), **Multiple choice** (any of a list) |
| **Layout** | **Header**, **Divider**, **Callout** (a note, with a **Look** of Information, Success, Warning or Danger) |

<Screenshot alt="The form designer: the canvas with a header and four fields, the field picker 'What goes here?' open between two fields, and the side panel on the right showing a selected Choice field's Label, Name in workflows and Choices" />

### Show a question only for some answers

1. Select the field.
2. Under **When It's Shown**, set **Show only when** to another field, and **…is** to the answer (or answers) that show it.

A hidden question isn't required, and its answer is dropped, so the workflow never gets answers to questions the person didn't see.

### Fill a choice list from an integration

A **Choice** or **Multiple choice** field can look its choices up live, for example the users in a client's Microsoft 365.

1. Select the field and, under **Choices**, tick **From an integration**.
2. Pick the **Integration** and its **Action**. Only read-only actions are offered, so filling in the form never changes anything.
3. If the action takes inputs, give each a value. **Use…** fills in an answer to another question or who's filling it in.
4. Set **List in the response**, **Value of each** and **Label of each** to say where the choices are in the response.
5. Optionally choose **Keep Choices For** (5 minutes to 1 day) so the form opens faster. **Refresh Choices** looks them up again now.

Forms whose choices come from an integration can't be offered in the client portal or through public links.

### Try it out

Switch the canvas to **Preview** (top right, next to **Design** and **Code**) to fill the form in as people will. Questions shown only for some answers come and go. Nothing is submitted.

**Code** shows the form's definition as YAML with a live preview beside it, for settings the designer doesn't cover. See [The form definition](#the-form-definition).

## Publish your changes

1. Click **Save Draft** (or press `Ctrl+S`). The draft is kept, but people still fill in the published version.
2. Click **Publish v**_n_. Optionally add **Release notes**, then click **Publish Version** _n_.

The header shows **Not published** for a form that has never been published, and **Draft not published** when you have saved changes that aren't live yet. **Versions** lists every published version, with **Live** on the one in use.

The form's **Name**, **Description** and where it's offered are **Details**. They change as soon as you click **Save Details**, without a new version.

<Video title="Building and publishing a form" summary="60–90s: New Form, add a Text and a Choice field, make one show only for an answer, Preview it, Save Draft, Publish v1, then fill it in from Engine → Forms" />

## Offer a form as an Action

An **Action** is a form technicians run from a record's page, such as **Reset MFA** on a contact or **Add to a group** on a client.

1. Open the form in the designer and click the form's title to see **Details**.
2. Set **Offered as an Action on** to **Clients**, **Contacts** or **Tickets**.
3. Click **Save Details**.

The form now shows in the **Actions** card on those pages, for records in the form's organization and below. Click **Run** next to it to fill it in for that record. The workflow gets the record as `trigger.context` (see [What a workflow gets](#what-a-workflow-gets)). Run from a ticket, the contact is the ticket's requester, and the ticket's history notes which Action was run.

## Offer a form in the client portal

1. In **Details**, tick **Offer in the client portal**.
2. Optionally type a **Portal category**, such as "Accounts", to group forms in the portal.
3. Click **Save Details**.

Your clients' contacts see it under **Request Something** in the [client portal](portal.md). The workflows run as each workflow's run-as service account, not as the contact.

## Share a public link

A public link lets anyone fill the form in without signing in, for example from a client's intranet.

1. In the designer, open the **More** menu (**…**) and click **Public Links…**.
2. Type a **Link name** (who it's for, such as "Contoso staff"), and optionally when it **Expires**.
3. Click **Make a Link**. Copy the link now: it's shown only once.

**Turn Off** next to a link stops it at once. Each link is for one organization, the runs act as each workflow's run-as service account, and the person submitting only sees that their answers were sent.

**Also sign people up for marketing email.** With [Marketing](marketing.md) on, a link can also be a [sign-up form](marketing.md#signup-forms), so one form both starts its workflows and records marketing consent (for example an event registration). When you make the link, choose a **Marketing Sign-Up** form, and which of this form's text fields hold the **Email**, and optionally the first name, last name and company. The public page then shows the sign-up form's consent text by an unticked box. People who tick it are signed up exactly as on the sign-up form's own page: with **Email a confirmation link first** on they're emailed a link and nothing is recorded until they follow it, and the sign-up keeps what they agreed to, when, and their IP address and browser. People who don't tick it only send their answers. Making such a link needs **Manage marketing** where the sign-up form is.

::: warning
A public link can be used by anyone who has it. Don't ask for anything on a public form that you wouldn't accept from a stranger.
:::

## See what was submitted

Click **Submissions** in the designer's top bar to see recent submissions, who sent them and the runs they started. Answers to **Secret** fields are never stored; they show as `«redacted»`.

## Archive or delete a form

In the **…** menu, **Archive** stops a form from being filled in; **Restore** brings it back. **Delete…** removes the form with its versions, links and submissions. Huxley won't delete a form while an active workflow still has a trigger for it: the confirmation lists those workflows, so you can change or archive them first. Forms installed from built-in packs can't be deleted.

## Connect a form to a workflow

A workflow starts from a form with a **form trigger**. In the workflow's visual editor, add a **Form** trigger and pick the form; in YAML:

```yaml
triggers:
  - type: form
    form: laptop-request    # the form's key
```

The workflow's inputs should match the form's fields. A workflow whose inputs don't fit the answers doesn't start, and the person submitting is told which one. See [Workflows](workflows.md).

## Reference

This section is for automation builders who edit the YAML or use the API.

### What a workflow gets

When a form is submitted:

- The answers are the workflow's `inputs`, by each field's name in workflows.
- The run happens in the organization the form was filled in **for**. It acts as the person who submitted it, or, from the portal or a public link, as the workflow's run-as service account.
- `trigger.form` is the form's key and `trigger.submission` the submission's id.
- From an Action or the portal, `trigger.context` holds the record:

| `trigger.context.…` | |
|---|---|
| `client` | `id`, `name`, `kind` |
| `contact` | `id`, `name`, `first_name`, `last_name`, `email`, `phone`, `mobile`, `external_ids` (for example `entra`) |
| `ticket` | `id`, `reference`, `title`, `priority`, `status`, `type`, `queue`, `assignee` |

A **Secret** answer is kept encrypted in the run, even if the workflow doesn't mark that input secret, and masked like other [secrets](workflows.md).

### The form definition

A form is a **JSON Schema** of its answers (`schema`, an object) plus **UI hints** (`ui`). **Code** in the designer shows both as YAML.

| Field | Schema |
|---|---|
| Text | `{ "type": "string" }`, with `maxLength`, `pattern`, … |
| Long text | a string, with the hint `{ "widget": "textarea" }` |
| Email, URL, date, date and time, time | a string with `format: email \| uri \| date \| date-time \| time` |
| Phone number | a string with a `pattern`, and the hint `{ "widget": "phone" }` |
| Secret | `{ "type": "string", "writeOnly": true }` |
| Choice | a string with `enum` |
| Multiple choice | `{ "type": "array", "items": { "type": "string", "enum": [...] } }` |
| Number, whole number | `number`, `integer`, with `minimum`, `maximum`, … |
| Slider | a `number` or `integer` with `minimum` and `maximum`, and the hint `{ "widget": "slider", "step": 1 }` |
| Checkbox, switch | `boolean`; a switch has the hint `{ "widget": "switch" }` |

`title` is a field's label, and `required` lists the fields that must be answered. UI hints can set `order` (the fields' order) and, per field, `widget`, `help`, `placeholder`, `show_if` and `options_from`. The designer keeps settings it doesn't show, such as `minLength`, when you switch back to **Design**.

Headers, dividers and callouts live only in the UI hints, under a name of their own listed in `order`, with `display`:

```yaml
ui:
  order: [about, name, line, careful, laptop]
  about: { display: header, title: About you, text: A few quick questions. }
  line: { display: divider }
  careful: { display: callout, tone: warning, title: Heads up, text: Laptops take a week. }
```

A callout's `tone` is `info`, `success`, `warning` or `danger`. Headers and callouts can have a `show_if` too.

**Conditional questions:** `"show_if": { "field": "kind", "equals": "existing" }`, or `"in": [...]` for several values. With no value, the field shows once the other field is answered. A multiple-choice field matches if any of its answers does. Huxley works out what's hidden again on submit, including fields hidden by hidden fields.

### Choices from an integration or a dataset

```json
"options_from": {
  "action": "msgraph/listUsers",
  "connection": "contoso",
  "with": { "$top": 100, "$filter": "department eq '{{ answers.department }}'" },
  "items": "value",
  "value": "id",
  "label": "displayName",
  "cache": "1h"
}
```

- `items` is where the list is in the response, as a dot-separated path; leave it out if the response is the list. `value` and `label` are paths within each item.
- `connection` is optional; the default is the nearest connection the organization may use.
- Only GET actions are allowed. Up to 1,000 choices per field. On submit, Huxley checks the answer against the current (or cached) choices.
- The action's inputs (`with`) can use `{{ … }}` expressions reading `answers.<field>` (another question's answer so far), `user.id`, `user.email`, `user.name` and `org.id`. Anything else, or the field's own answer, is refused when the form is saved. A field whose inputs read other answers waits for them ("Answer “Department” first.") and looks its choices up again when they change. An input that reads an answer lets the person filling in choose it, so only do that where it's safe.
- `cache` is `<n>m`, `<n>h` or `<n>d`, from a minute to a day. Cached choices are kept per organization and per value of the inputs (and per person when the inputs read `user`), never shared between organizations, and shared by every API server. Changing `options_from` looks them up afresh; expired ones are removed by the daily [retention sweep](operations.md#data-retention).

Choices can also come from a [dataset](datasets.md): `options_from: { dataset, filters, value, label }`, from the rows of the form's organization and those below it.

### Pack form files

In a pack's form file, `spec.action_for` (`client`, `contact` or `ticket`) makes the form an Action, and `portal: true` with an optional `portal_category` offers it in the portal. See [Pack authoring](pack-authoring.md).

### Public link details

Links look like `/f/hxf_…`; only a hash is kept. They're limited to 30 requests a minute per client address. A workflow whose run-as account is disabled doesn't start. While a form has active links, a version that looks choices up through an integration can't be published.

### API

| | |
|---|---|
| `POST /api/v1/forms/{id}/submissions` | Submit answers; send `context: { contactId, ticketId }` to run it as an Action |
| `PUT /api/v1/forms/{id}/draft` | Save the draft, with the `revision` you loaded |
| `POST /api/v1/forms/{id}/publish` | Publish the draft as the next version |
| `GET /api/v1/forms/{id}/versions` | Published versions |
| `PUT /api/v1/forms/{id}` | Change the details (name, description, Action, portal) |
| `DELETE /api/v1/forms/{id}` | Delete; `409` with `usedBy` while an active workflow has a trigger for it |

Creating a form with `"publish": true` publishes version 1 at once. See the [API reference](https://docs.usehuxley.io/api/reference/).

### Permissions

| Permission | Allows |
|---|---|
| `form:submit` | Filling in forms |
| `form:manage` | Creating, editing, publishing, archiving, restoring and deleting forms, and making public links |

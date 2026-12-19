# Forms

A form is a set of questions people answer to start workflows (design doc §6.8). Find forms under **Forms**: fill one in, or create and edit them with `form:manage`.

## Building a form

A form's editor is laid out like the workflow editor. The form is drawn on a canvas, as people will see it, with a side panel on the right.

- **Add a field:** click **Add a Field** at the bottom, or a **+** between two fields. The side panel lists the kinds of answer to pick from: text, long text, email, secret, number, whole number, date, date and time, checkbox, choice, or multiple choice.
- **Edit a field:** click it. The side panel shows its label, type, whether it's required, help text and a placeholder, its choices (fixed, or from an integration), and when it's shown.
- **Move a field:** drag it, or select it and use its arrows. Its tools also **Duplicate** and remove it.
- **Form settings:** with nothing selected (or after clicking the form's title on the canvas), the side panel shows its details and any fields that need fixing.
- **Preview:** switch the canvas to **Preview** to fill the form in as people will. Fields shown only for some answers come and go; nothing is submitted.

Each field has a **name in workflows**, which a workflow reads as `inputs.<name>`. It's made from the label until you change it, and uses lowercase letters, digits and underscores.

**Code** (next to **Design** and **Preview** at the canvas's top right) shows the definition behind the fields as YAML (`schema` and `ui`, as in the form's [file](adr/0130-item-documents.md)), with a live preview beside it, for anything the designer doesn't cover, such as `minLength`, `pattern` or `minimum`. The designer keeps those settings when you switch back to **Design**.

**Submissions** and **Versions** open from the editor's top bar; **Public links** is in its **…** menu, along with **Fill It In**, **Archive**, **Restore** and **Delete…**. Deleting a form removes its versions, links and submissions too. It's refused while an active workflow has a form trigger on it: the confirmation lists which, and archiving them first lets it go (`DELETE /api/v1/forms/{id}`, 409 with `usedBy`).

### Drafts and versions

The fields are a **draft** until they're published, like a workflow ([ADR-122](adr/0122-drafts-for-forms-scripts-and-snippets.md)):

- **Save Draft** keeps the fields without changing what people fill in.
- **Publish** makes the saved fields the next version, with optional release notes. That version is what's filled in: on the Forms page, as an Action, in the client portal and through public links. Each submission records the version it answered.
- A new form can't be filled in, or offered as an Action or in the portal, until it's published.
- Its name, description, and where it's offered (**Details**, in the side panel when no field is selected) change at once, without a version.

The API is `PUT /api/v1/forms/{id}/draft` (with the `revision` you loaded), `POST /api/v1/forms/{id}/publish`, `GET /api/v1/forms/{id}/versions`, and `PUT /api/v1/forms/{id}` for the details. Creating with `"publish": true` publishes version 1 at once.

## Definition

A form is a **JSON Schema** of its answers (an object), plus **UI hints**.

| Field | Schema |
|---|---|
| Text | `{ "type": "string" }`, with `maxLength`, `pattern`, … |
| Long text | a string, with the hint `{ "widget": "textarea" }` |
| Email, URL, date, date and time, time | a string with `format: email \| uri \| date \| date-time \| time` |
| Phone number | a string with a `pattern`, and the hint `{ "widget": "phone" }` |
| Choice | a string with `enum` |
| Several choices | `{ "type": "array", "items": { "type": "string", "enum": [...] } }` |
| Number, whole number | `number`, `integer`, with `minimum`, `maximum`, … |
| Slider | a `number` or `integer` with `minimum` and `maximum`, and the hint `{ "widget": "slider", "step": 1 }` |
| Checkbox, switch | `boolean`; a switch has the hint `{ "widget": "switch" }` |

`title` is a field's label, and `required` lists the fields that must be answered. UI hints can set `order` (the fields' order) and, per field, `widget`, `help` and `placeholder`. The editor shows a live preview as you change it.

Headers, dividers and callouts go between the questions. They ask nothing, so they live only in the UI hints: under a name of their own (listed in `order` where they go) with `display`:

```yaml
ui:
  order: [about, name, line, careful, laptop]
  about: { display: header, title: About you, text: A few quick questions. }
  line: { display: divider }
  careful: { display: callout, tone: warning, title: Heads up, text: Laptops take a week. }
```

A callout's `tone` is `info`, `success`, `warning` or `danger`. Headers and callouts can have a `show_if` too.

## Actions

A form can be an **Action**: something technicians run on a client, a contact or a ticket, such as *Reset MFA* or *Add to a group*. In the form's editor, set **Offered as an Action on** to clients, contacts or tickets. A form that isn't an Action is filled in from **Forms** as usual.

**Where Actions show.** On a client's, contact's or ticket's page, the **Actions** card lists the Actions for that kind of record. It lists those owned by the record's organization or one above it. Choosing one opens the form for that record's organization, and says what it runs on.

**What workflows get.** The workflows it starts get the answers as `inputs`, and the record as `trigger.context`:

| `trigger.context.…` | |
|---|---|
| `client` | `id`, `name`, `kind` |
| `contact` | `id`, `name`, `first_name`, `last_name`, `email`, `phone`, `mobile`, `external_ids` (e.g. `entra`) |
| `ticket` | `id`, `reference`, `title`, `priority`, `status`, `type`, `queue`, `assignee` |

Run from a ticket, the contact is its requester, and the ticket's history records which Action was run. Huxley checks that the contact or ticket belongs to the organization the form is for, and that you can see it.

**From the API.** Through the API, send `context: { contactId, ticketId }` with the submission (`POST /api/v1/forms/{id}/submissions`). A pack's form can be an Action too, with `action_for` in its file's `spec`.

## In the client portal

Tick **Offer in the client portal** in the editor (or `portal: true`, with an optional `portal_category`, in the `spec` of a pack's form file) to list the form under **Request Something** in the client portal. Contacts of the form's organization and those below it can fill it in. The runs act as each workflow's run-as account, and get the contact and their company as `trigger.context`. Such forms can't look choices up through an integration. See [the client portal](portal.md#requests).

## Secret answers

A **Secret (password)** field, which is `{ "type": "string", "writeOnly": true }` in the schema, is for answers such as a temporary password or a PIN. It shows as a password box. The stored submission keeps only `«redacted»`, and the runs it starts keep the answer encrypted, even if the workflow doesn't mark that input secret. Workflows read it as `inputs.<name>`, with the same masking as secrets (see [workflows](workflows.md#variables-and-secrets)).

## Questions that depend on answers

A field can be shown only when another field's answer is one of some values. In the designer, select the field and use **Show only when … is …** in the side panel. In the YAML, use the UI hint `"show_if": { "field": "kind", "equals": "existing" }`, or `"in": [...]` for several values; with no value, the field is shown once the other field is answered. A multiple-choice field matches if any of its answers does.

A hidden field isn't required, and **its answer is dropped**, also when what hides it is itself hidden. Huxley decides this again when the form is submitted, so a workflow never sees answers to questions the person wasn't shown.

## Choices from an integration

A choice field can take its choices from a **read-only (GET) integration action**, such as the users in a Microsoft 365 tenant. In the designer, select the field, tick **From an integration** under its choices, then pick the **Integration** and its **Action** from those the form's organization can use. In the YAML, use the hint:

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

- `items` is where the list is in the response, as a dot-separated path; leave it out if the response is the list.
- `value` and `label` are paths within each item.
- `connection` is optional; the default is the nearest connection the organization may use, as for actions.

The choices are looked up for the organization the form is being filled in for, with up to 1,000 per field. On submit, Huxley looks them up again (or uses the cached ones, below), so an answer must be one of the current choices. Actions other than GET are refused, so filling a form in can't change anything.

### The action's inputs

If the action has inputs (its parameters), the designer lists them under the action; required ones are marked. Each takes a value, or an expression in `{{ … }}` (the same Jinja as in workflows) that reads:

| Name | What it is |
|---|---|
| `answers.<field>` | The answer to another question on the form, so far. |
| `user.id`, `user.email`, `user.name` | The person filling the form in. |
| `org.id` | The organization it's being filled in for. |

The **Use…** menu next to each input fills in one of these. A field whose inputs read other answers waits for them ("Answer “Department” first.") and looks its choices up again when they change. Anything else (secrets, variables, other names) is refused when the form is saved, as is an input that reads the field's own answer. A lookup reading an answer lets whoever fills the form in choose that input, so only pass answers to inputs where that's fine.

### Caching the choices

`cache` keeps an action's choices for a while, so the form opens without waiting for the vendor's API: in the designer, **Keep Choices For** (5 minutes, 15 minutes, 1 hour or 1 day). In the YAML it's `<n>m`, `<n>h` or `<n>d`, from a minute to a day; leave it out to look the choices up every time.

- Choices are kept **per organization** they were looked up for, and per value of the inputs (so per department, in the example above). When the inputs read `user`, they're kept **per person** too. They are never shared between organizations.
- Changing anything in the field's `options_from` looks them up afresh; the old ones expire on their own.
- **Refresh Choices** under the field looks them up again now (and keeps the new ones).
- They're kept in the database, so every API server shares them. Expired ones are removed by the daily [retention sweep](operations.md#data-retention).
- Submitting checks the answer against the same cached choices the person saw.

## Public links

In a form's editor, open **Public links** from the **…** menu, and make a link that anyone can use to fill the form in **without signing in**, for example on a client's intranet or website.

- **One organization:** each link is for one organization, the form's or one below it, and can have an expiry. The link (`/f/hxf_…`) is shown once; only a hash of it is kept. **Turn Off** stops it at once.
- **Who the runs act as:** each workflow's **run-as service account** (or no one), as webhooks do, never a person. A workflow whose run-as account is disabled doesn't start.
- **What submitters see:** only that their answers were sent, nothing about the runs. Submissions record the link they came through.
- **Rate limit:** 30 requests a minute per client address.
- **No looked-up choices:** forms that look choices up through an integration can't have public links, because the lookup would show integration data to anyone with the link. While a form has active links, a version that looks choices up can't be published.

Making and turning off links needs `form:manage`.

## Starting workflows

A workflow listens for a form with a trigger:

```yaml
triggers:
  - type: form
    form: laptop-request    # the form's key
```

When someone submits the form:

- The answers are checked against the form. Problems are shown next to their fields.
- Every published workflow in the **form's organization** with a trigger for the form starts, with the answers as its inputs.
- The runs happen in the organization the form was filled in **for**: the form's organization or one below it, such as a client. They act as the person who submitted it.
- A workflow whose inputs don't match the answers doesn't start, and the submitter is told which one.
- Each submission is kept with its runs. People who manage the form see recent submissions on its edit page.

## Permissions

| Permission | Allows |
|---|---|
| `form:submit` | Filling in forms (technicians have it) |
| `form:manage` | Creating, editing, publishing, archiving, restoring and deleting forms |

Choices can also come from a [dataset](datasets.md): `options_from: { dataset, filters, value, label }`.

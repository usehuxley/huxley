# Expressions

Expressions are the small formulas inside `{{ }}` that fill in values while a workflow runs: a person's name from the inputs, an ID from an earlier step, today's date, a value from a variable. This page explains how to write them, what they can read, and the functions you can use.

**Who this is for:** anyone building [workflows](workflows.md), [forms](forms.md) or [snippets](snippets.md). You don't need to be a programmer: most expressions are a single name, such as `{{ inputs.email }}`.

## The basics

Anywhere a step setting accepts an expression, you can mix plain text with `{{ }}`:

| You write | You get |
|---|---|
| `Hello {{ inputs.name }}` | *Hello Ada* |
| `{{ steps.lookup.output.body.id }}` | The `id` that the step called *lookup* returned |
| `{{ vars.helpdesk_email }}` | The organization's *helpdesk_email* variable |
| `{{ inputs.name or 'there' }}` | The name, or *there* if none was given |
| `{{ inputs.email \| lower }}` | The email address in lower case |
| `{{ steps.users.output.total > 10 }}` | `true` or `false` |

A few rules of thumb:

- **Read with dots.** `steps.lookup.output.body.id` means: the steps, then *lookup*, then its output, then the body, then the id. For a list, use a number in square brackets: `steps.users.output.rows[0]`.
- **Change values with filters.** A `|` passes the value through a filter, such as `lower`, `upper`, `trim`, `length` or `default('none')`.
- **Text in quotes.** Inside `{{ }}`, write text in quotes: `'world'`.
- **Let the editor help.** In the visual editor, typing inside `{{ }}` suggests what this step can read, and mistakes are underlined as you type.

<Screenshot alt="A step's Title field in the workflow editor with the start of an expression typed and the completion list showing the steps that have run by then" />

## Check an expression with the last run

Expression fields in the visual editor have **Preview with the Last Run**. It works the field out against the workflow's most recent run (a test run is enough), as a top-level step would see it: the inputs, trigger, the steps' recorded outputs, variables and run details. Mistakes are shown instead of failing. Secrets stay hidden as `«redacted»`, and `secrets.*` isn't available in a preview.

1. Test-run the workflow once (see [Test a draft](workflows.md#test-a-draft)).
2. Select a step and click **Preview with the Last Run** under the field.
3. Adjust the expression until the preview shows what you want, then save.

## What you can read

| Name | What it is |
|---|---|
| `inputs` | The run's inputs, such as `inputs.email`. A form's answers arrive here. |
| `trigger` | What started the run: a webhook's body and headers, an event, a polled item, a form submission. |
| `steps.<id>.output` | The result of a step that has already run. |
| `vars` | The organization's [variables](workflows.md#use-variables-and-secrets), inherited down the organization tree. |
| `secrets.<name>` | Secret variables; see [Secrets](#secrets). |
| `org` | The organization the run is in. |
| `actor` | Who the run acts as. `actor.id` is their user id. |
| `run` | The run itself, including `run.vars` set by **Set variables** steps. |
| `env` | The environment the run is in. |
| `connections` | Your integrations' connections. |
| `item`, `loop` | Inside **For each**: the current item (or the name you chose) and `loop.index` and friends. |
| `page` | Inside **Each page**: `page.items`, `page.number` and `page.count`. |
| `callback` | In a **Wait for callback** step's request: `callback.url`. |
| `error` | Inside **Try**'s catch and **If the run fails**: the error being handled. In **Always**: the run's error, or null. |
| `outputs` | Inside **If the run succeeds** and **Always**: the run's outputs. |
| `outcome` | Inside **Always**: `succeeded`, `failed` or `cancelled`. |

A step can only read steps that will have run before it. Before you can publish, Huxley checks every expression and points out unknown names and references to steps that can't have run yet: later steps, the other side of an **If**, **Switch** or **Parallel**, or steps inside a loop from outside it (read the loop's own output instead).

## Missing values

Reading something that isn't there, such as `inputs.phone` when no phone was given, gives an empty value: `null` as a result, and false in a condition. But reading *through* it (`inputs.phone.number`) is an error, and so is printing an undefined name. When something may be missing:

- `{{ inputs.phone | default('none') }}` uses a fallback.
- `{{ inputs.phone | default_if_none('none') }}` also replaces `null`.
- `{% if inputs.phone is defined %}…{% endif %}` tests for it.

## Secrets

`secrets.<name>` reads a secret variable. Huxley keeps secrets out of run history:

- Any expression that reads a secret, or calls `secrets.generate()`, is **tainted**: the step gets the real value, but the run records it as `«redacted»`.
- Known secret values are also masked wherever they appear in recorded inputs and outputs.
- `secrets` itself prints as `«redacted»` and can't be listed.

Inputs marked as secret (`writeOnly: true`), such as a password typed into a form, are treated the same way.

## Reference

### Typed values and text

- A value that is exactly one `{{ … }}` keeps its **type**: `"{{ steps.lookup.output.items }}"` is a list, `"{{ inputs.count > 2 }}"` is a boolean.
- Any other text with `{{ }}` in it becomes text: `"Hello {{ inputs.name }}"`.
- Objects and lists are worked out field by field. Numbers, booleans and text without `{{ }}` pass through unchanged.

Expressions are Jinja templates, evaluated by [minijinja](https://github.com/mitsuhiko/minijinja) in a sandbox.

### Filters and functions

Everything in Jinja's built-ins works (`lower`, `upper`, `trim`, `join`, `map`, `selectattr`, `tojson`, `default`, …), as do Python-style methods (`name.upper()`, `text.split(',')`, `d.items()`) and `now()` with `datetimeformat`, `dateformat` and `timeformat`. Huxley adds:

| Filter or function | What it does | Example |
|---|---|---|
| `from_json`, `to_json(pretty=false)` | Read or write JSON text | `{{ body \| from_json }}` |
| `b64encode(urlsafe=false)`, `b64decode` | Base64 | `Basic {{ (user ~ ':' ~ pass) \| b64encode }}` |
| `hash(algorithm='sha256')` | A hex hash, `sha256` or `sha512` | `{{ email \| hash }}` |
| `slugify` | Text to a URL-friendly key | `"Hello World"` → `hello-world` |
| `regex_match`, `regex_search`, `regex_replace`, `regex_findall` | Regular expressions | `{{ subject \| regex_search('#[0-9]+') }}` |
| `parse_feed` | RSS, Atom or JSON feed text to `{feed, items}`, like the [`feed.read`](workflows.md#feeds) step's output (no network: the text must be in hand) | `{{ (steps.get.output.body \| parse_feed).items \| length }}` |
| `default_if_none(value)` | A fallback for `null` as well as missing values | `{{ phone \| default_if_none('none') }}` |
| `uuid()` | A new unique id (UUIDv7) | `{{ uuid() }}` |
| `distance_km(lat1, lon1, lat2, lon2)` | The straight-line (great-circle) distance in kilometres between two points, such as two [sites](crm.md#site-maps)' `latitude` and `longitude` | `{{ distance_km(a.latitude, a.longitude, b.latitude, b.longitude) \| round(1) }}` |
| `lookup(dataset, column=value, …)` | One row of a [dataset](datasets.md#looking-up-one-row), or `none` | `{{ lookup('m365-users', upn=inputs.email).display_name }}` |
| `snippet(key, render=false, …)` | A [snippet](snippets.md)'s text (a JSON snippet's value). With `render=true` or other named arguments, its own `{{ }}` are filled in first | `{{ snippet('welcome-email', render=true) }}` |
| `secrets.generate(length=24)` | A random password, 8 to 256 characters | `{{ secrets.generate(length=32) }}` |

Regular expressions use Rust's `regex` syntax: fast and safe, but without backreferences.

### Limits

Each evaluation is limited in how much work it may do, how deeply it may nest, and to a 1 MiB result. Expressions can't load templates, read files or reach the network.

### API

`POST /api/v1/workflows/{id}/preview` evaluates `expression` against the workflow's latest run, or `runId`. It needs Edit workflows (`workflow:write`). See the [API reference](https://docs.usehuxley.io/api/reference/).

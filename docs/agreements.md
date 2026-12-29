# Agreements

An agreement records what a client has signed up for: which work it covers, the hourly rates for work it doesn't cover, and any recurring fee. Huxley uses it to decide whether each bit of time logged on a ticket is covered or billable, and billing uses it to build invoices.

**Who this is for:** account managers and billing staff who set up client agreements, and technicians who want to know whether their time on a ticket is covered.

**Before you start:**

- The **Contracts** module must be on (it also holds the [product catalog](catalog.md)).
- To see agreements you need **view agreements** (`agreement:read`) at the client. Technicians and read-only users have it.
- To add or change them you need **manage agreements** (`agreement:manage`).

## Kinds of agreement

Pick the kind that matches the contract you signed:

| Kind | What it means |
|---|---|
| **Managed services** | A recurring fee covers some kinds of work, optionally up to a number of hours each calendar month. Work beyond those hours is **overage**, billed at the agreement's rates. |
| **Block hours** | The client buys a block of hours for the term. Covered work draws the block down. |
| **Time and materials** | All billable work is billed at the agreement's rates. |
| **Project** | Like time and materials, for a single piece of project work. |

## See all agreements

Go to **Business → Agreements** to see every agreement you can see, across all your clients and providers. Each shows its organization, kind, term and status.

- **Search agreements** by the agreement's or the organization's name.
- **Status**: **Current** (drafts and active ones, the default), **Active**, **Draft**, **Cancelled** or **All**.

Click an agreement to open its organization's **Agreements** tab, where you can change it.

If you can manage agreements (`agreement:manage`), **New Agreement** adds one from here: choose the **Organization** it's for (a client, a provider or your MSP), then fill it in as in [Add an agreement](#add-an-agreement).

## See a client's agreements

1. Go to **Clients → Clients** and open the client.
2. Click the **Agreements** tab. The tab shows how many agreements the client has.

Each agreement shows its kind, its status (**Draft**, **Active** or **Cancelled**), its term, what it covers, its rates, its recurring lines and its SLA. Active agreements also show **This month**: the hours covered and billable so far, and every time entry with its outcome (see [How time is decided](#how-time-is-decided)).

### Your MSP's own agreements

An agreement can also belong to your MSP (or another provider): it then applies to every client below it that has no agreement of its own for the work (see [How time is decided](#how-time-is-decided)). To see and add them, go to **Clients → Providers**, open the provider and click its **Agreements** tab. It works the same as a client's.

<Screenshot alt="A client's Agreements tab: a Managed services agreement marked Active, with its coverage line, rates, a recurring line, and 'This month: 6 h covered, 1.5 h billable' above a list of time entries with Covered and Overage badges" />

## Add an agreement

1. Open the client and click the **Agreements** tab, then click **New Agreement**. Or go to **Business → Agreements**, click **New Agreement** and choose the client under **Organization**.
2. Fill in the basics:
   - **Agreement name**, **Kind** and **Currency**.
   - **Status**: leave it as **Draft** while you set it up, and change it to **Active** when it should start counting.
   - **Starts**, and **Ends** (leave **Ends** empty if it's ongoing).
3. For **Managed services** and **Block hours**, fill in **What it covers**:
   - Leave **All work types** ticked, or untick it and choose the work types the agreement covers.
   - Optionally tick asset types. Time is then covered only on tickets linked to an asset of one of those types. This needs the Assets module.
   - **Hours included a month** (managed services; leave it empty for unlimited) or **Hours in the block** (block hours).
4. Under **Rates for billable time (per hour)**, set the **Default rate**. Click **A Rate for a Work Type** to charge a different rate for a particular work type.
5. Set the **Billing increment (minutes)**. Billable time on each entry rounds up to it, for example to 15 minutes.
6. Under **Recurring lines (the fee)**, add each recurring charge:
   - **Add from the catalog…** adds a line for a recurring product from the [catalog](catalog.md). The line gets the product's name and billing, and its price is shown in **Unit price**. If you can see costs, the line also shows its cost and the margin. A line keeps the cost it was first saved with, so a later change to the product's cost in the catalog doesn't change the margin shown. Choosing another product, or removing the line and adding it again, takes the product's cost at that time. If you can see costs, each line also has a **Unit cost** field: it starts at the line's saved cost, and you can type another. Left empty, the line takes its product's cost today. Agreements made from a sales order keep the order lines' costs. Without **see costs** (`cost:read`), lines come without their cost in the app, the API and the agreement's PDF, and saving keeps each line's cost as it was. One-time products aren't listed here, because they go on a quote or an invoice.
   - **Add a Line** adds an empty line. Pick a **Product**, or type a **Description** for something that isn't in the catalog.

   Then set the **Quantity**. Leave the **Unit price** empty to use the product's price: the line then follows the catalog when the price changes. Check how often it's **Billed**: **Monthly**, **Quarterly** or **Annual**.
7. Optionally choose an **SLA** for the client's new tickets (see [SLA](#sla)), a **Priority** (lower goes first when several agreements apply), the **Renewal notice (days)**, and tick **Renews automatically**.
8. Add any **Notes** and click **Save**.

<Video title="Setting up a managed services agreement" summary="45–60s: open a client, Agreements tab, New Agreement, choose Managed services, untick All work types and pick two, set 10 hours a month and a default rate, add a monthly recurring line from the catalog, set Active and Save" />

## Change, cancel or delete an agreement

Click the agreement's name on the **Agreements** tab to open it, make your changes and click **Save**.

- To end an agreement, set its **Status** to **Cancelled**. Agreements that have been active are cancelled rather than deleted, so time already billed under them stays explained.
- A **Draft** agreement can be removed with **Delete Draft**.

## Have an agreement signed

With the **Signing** module on, **Send for Signature** next to an agreement opens a draft envelope with the agreement as a PDF and a signature page. Add who signs, place their fields and send it. See [Document signing](signing.md#agreements).

## How time is decided

Every time entry on a ticket falls under **one** agreement, or none.

1. Huxley looks at the agreements that apply on the day the work was done: active, within their term, at the ticket's client or an organization above it. The nearest organization comes first, then the lowest **Priority**, then the oldest.
2. The first one that covers the entry (its work type, and its asset types if any are set) is used.
3. If none covers it, the first **Time and materials** or **Project** agreement bills it.
4. Otherwise the first agreement is used, and the work counts as outside its coverage.

Each entry then gets an **outcome**:

| Outcome | Meaning |
|---|---|
| **Covered** | Within the agreement's coverage and allowance. |
| **Partly covered** | The allowance ran out during this entry; the rest is billable. |
| **Overage** | Covered work, but the allowance is already used up. |
| **Billable** | Outside coverage, or under a time-and-materials or project agreement. |
| **Not billable** | The entry is marked non-billable. |
| **No agreement** | No agreement applies. Billing charges it at your default hourly rate. |

Things to know:

- **Allowances are used in order** of the day worked, then when the entry was logged. Logging earlier work late moves it ahead of later work.
- **Billable amounts** are the billable hours (rounded up to the billing increment) times the work type's rate, or the default rate.
- **Outcomes are worked out each time you look**, so changes to time entries, agreements, rates or asset links show straight away. Once time is invoiced, the invoice keeps what it billed.

On a ticket, each time entry shows its outcome, the agreement and the billable time and amount.

## SLA

An agreement can name an **SLA** policy. While the agreement is in force, new tickets at its client, and at organizations below it, get that SLA.

- An SLA set directly on an organization nearer the ticket wins. On the same organization, the agreement wins.
- When several agreements name an SLA, the nearest wins, then the lowest priority number.
- Existing tickets keep the SLA they were opened under.

See [Service desk](servicedesk.md) for SLAs themselves.

## Renewals

- **Renewal notice:** once per term, when an active agreement comes within its **Renewal notice (days)** of its end date (30 by default), Huxley sends the `contract.renewal_due` event (`agreement_id`, `name`, `kind`, `ends_on`, `days_left`, `auto_renew`). A new end date re-arms it.
- **Renews automatically:** the agreement rolls on to a new term of the same length the day after it ends, and its allowances start again. Huxley sends `contract.renewed` (`agreement_id`, `name`, `starts_on`, `ends_on`, `automatic`) and records the renewal in the audit log.

With the built-in **Agreement renewals** pack (installed for you when the module is turned on), the client's account managers are told when a renewal is due and when an agreement renews (without an account manager, the people who manage agreements there). Copy its **Remind account managers about a renewal** workflow to do more, such as open a renewal opportunity or ask for an approval. See [Packs](packs.md#built-in-packs).

Workflows can also change agreements:

- **Update an agreement** (`core.contract.update`) changes its status, end date, automatic renewal, renewal notice or notes, for example to mark it active once it's signed.
- **Renew an agreement** (`core.contract.renew`) renews one whose term has ended, the same way automatic renewal does. To extend a term that's still running, change its end date instead.
- **Get an agreement** (`core.contract.get`) and **Agreement usage** (`core.contract.usage`) read one and the time that fell under it in a period, for example to warn when a block of hours is nearly used up.

A new agreement sends `contract.created` (`agreement_id`, `name`, `kind`, `status`, `starts_on`, `ends_on`, `auto_renew`).

## For administrators

- **Your standard rate.** Time with no agreement is billed at the **Default hourly rate** in **Settings → Billing**. You don't need an agreement just to bill ordinary work. See [Invoicing](billing.md#for-administrators).
- **A typical setup** is a **Managed services** agreement on each managed client covering the work types in their plan, with other work billed at your default rate or a client-specific **Time and materials** agreement.
- **Agreements at your MSP.** To add an agreement at your MSP (for example a time-and-materials agreement that covers every client below it), use **New Agreement** on **Business → Agreements** and choose your MSP as the **Organization**.
- **Only approved time.** With **Bill only time on approved timesheets** on in **Settings → Billing** (the client's provider's setting), the usage shown here and billing runs count only time on approved timesheets. See [Billing settings](billing.md#billing-settings) and [Timesheets](workforce.md#timesheets).
- Changes are recorded in the audit log as `agreement.created`, `agreement.updated` and `agreement.deleted`.

## API

See the [API reference](https://docs.usehuxley.io/api/reference/) for the full schemas.

| Endpoint | What it does |
|---|---|
| `GET /api/v1/agreements?orgId=` | Lists an organization's agreements. |
| `POST /api/v1/agreements` | Adds one: `{ "orgId", "agreement": { … } }`. |
| `GET`, `PUT`, `DELETE /api/v1/agreements/{id}` | Reads, changes (send the `version` you read) or deletes a draft. |
| `GET /api/v1/agreements/{id}/usage?from=&to=` | The time entries that fell under it, with totals. Defaults to this month. `approvedOnly=true` or `false` overrides the client's **Bill only time on approved timesheets** billing setting. |
| `GET /api/v1/tickets/{id}/time-coverage` | Each time entry on a ticket, with its outcome. |

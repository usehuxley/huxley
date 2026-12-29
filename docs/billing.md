# Invoicing

Invoicing turns the work Huxley tracks into invoices: billable time, delivered products, recurring agreement fees, project fees and billable expenses. Huxley works out **what to bill** and drafts the invoices for you to check. Your accounting system ([QuickBooks Online](quickbooks.md) or [Xero](xero.md)) stays the record for posted invoices, payments and tax.

**Who this is for:** billing and finance staff who run billing each period, check and approve invoices, and follow up on what clients owe.

**Before you start:**

- The **Invoicing** module must be on. It needs **Contracts** and **Clients** on too.
- To see billing you need **view billing** (`billing:read`). To run billing and edit invoices you need **run billing** (`billing:write`). To approve invoices you need **approve invoices** (`billing:approve`).
- An administrator should have set your rate, currency and payment terms (see [For administrators](#for-administrators)), and set up [agreements](agreements.md) for clients on managed plans.

## The billing cycle at a glance

1. **Run billing** for a period. Huxley makes a **draft invoice** for each client you pick. Nothing is sent.
2. **Check the drafts**: fix descriptions or prices, add lines, hold any you're unsure of.
3. **Review**, where your rules ask for it: a colleague approves the invoice before it can go out.
4. **Approve** the invoices. Huxley sets the issue and due dates.
5. **Sync** them to your accounting system, which marks them sent. Without accounting sync, mark them sent yourself.
6. **Follow up** on what's owed under **Business → Billing → Accounting → Receivables**.

<Video title="A billing run from start to finish" summary="60–90s: Business → Billing, pick last month as the Period, tick two clients, Bill 2 Clients, open a draft invoice, change a line's price and Save, Approve, then watch the Accounting card change from Syncing to Synced with an Open in QuickBooks link" />

## What gets billed

When you run billing for a period, Huxley gathers for each client:

- **Time**
  - Billable time worked in the period, after [agreement](agreements.md) coverage. Covered time isn't billed; overage and work outside coverage are.
  - Charged at the agreement's rate, or your **Default hourly rate** when no agreement prices it.
  - Time on one ticket at one rate becomes one line. So does time on a [development story](development.md#time-and-billing) (`DEV-<n> <title>`).
  - Time on fixed-fee or milestone projects isn't billed by the hour. Time on a not-to-exceed project stops at its cap.
  - With **Bill only time on approved timesheets** on, only approved weeks count.
- **Products:** sales order lines that have been delivered in full.
- **Recurring charges:** each active agreement's recurring lines, for every month, quarter or year that starts in the period. The first and last months of an agreement are prorated by days (for example "16 of 31 days").
- **Projects:** a fixed-fee project's fee once the project is completed, and a milestone project's milestones once reached. Set these in the project's **Billing** card (see [Projects](projects.md)).
- **Expenses:** approved billable expenses, with their markup, one line each. Expenses on fixed-fee or milestone projects are part of the fee. See [Expenses](expenses.md).

Each thing is billed once. Voiding an invoice makes everything on it billable again.

## Run billing

1. Go to **Business → Billing**. The page lists, by client, what's ready to bill: **Time**, **Products**, **Recurring**, **Projects**, **Expenses** and the **Total**.
2. Set the **Period** filter to the dates you're billing. If you bill for more than one provider, pick it with **Provider**. **Search clients** narrows the list.
3. Tick the clients to bill, then click **Bill 2 Clients** (the number follows your choice). With none ticked, the button bills every client in the list: it reads **Bill Everyone**, or **Bill 5 Clients** when you've searched or filtered.
4. Huxley makes a draft invoice for each client, one per currency, and lists the run under **Billing Runs**.

To see a run's invoices later, click **Invoices** next to it under **Billing Runs**.

<Screenshot alt="Business → Billing: the Period filter set to last month, a table of clients with Time, Products, Recurring, Projects, Expenses and Total columns and two rows ticked, the Bill 2 Clients button, and the Billing runs card below" />

## Check and edit a draft invoice

Open **Business → Billing → Invoices** and click an invoice. Filter the list by status (**Draft**, **Approved**, **Sent** or **Void**) and click **Search**.

On a draft you can:

- **Edit lines:** change a line's description, quantity or price, or click **Line** to add one, then click **Save**. Lines you change by hand are flagged. Removing a line makes what it billed billable again.
- **Hold** it: click **Hold**, say **Why**, and click **Hold**. A held invoice can't be approved until you click **Release**.
- **Void** it: makes everything it billed billable again.
- **Comment** in the **Comments** card, on the whole invoice or on one line. Pick someone in **Mention someone…** to tell them. Resolve a thread once it's settled.
- Download the **PDF**.

<Screenshot alt="A draft invoice page: the client's name and Draft badge at the top with the PDF, Save, Hold, Approve and Void buttons, the editable lines table with one line marked as changed by hand, the Review card saying it needs review because a line was changed, and the Comments card" />

## Get an invoice reviewed

Your administrator can set **review rules** that decide which invoices need a colleague's review before they're approved. Out of the box, an invoice with a line changed by hand needs review by administrators.

When a draft needs review, its **Review** card says why.

1. Save any changes first.
2. Click **Submit for Review**. Huxley sends it to the reviewers the rule names.
3. Each reviewer opens the invoice, optionally writes a comment, and clicks **Approve**, **Request Changes** or **Reject**. An approved review approves the invoice. You're told the outcome.

If the invoice changes after a decision, it needs a new review, and the reviewer sees what changed since. Someone with **approve without review** (`billing:review:override`) can click **Approve Without Review**. That's recorded and shown on the invoice.

## Approve invoices

- **One invoice:** open it and click **Approve**. The issue date is set to today and the due date follows your payment terms. A held invoice, or one that still needs review, can't be approved.
- **A whole run:** open the run's invoices from **Billing Runs** and click **Approve the Run**. Every draft that needs no review is approved. Invoices on hold or needing review are listed as exceptions. Leave **Submit those that need review** ticked to send those for review in the same step.

## Send invoices

If your accounting sync is set up, approved invoices go to your accounting system: either straight away, or when you click **Sync Now** in the invoice's **Accounting** card. Once synced, the invoice is marked sent.

Without accounting sync, send the PDF yourself and click **Mark Sent**. A sent invoice is locked.

## Correct a sent invoice

You can't edit an invoice that's gone out. Make a credit memo instead:

1. Open the invoice and click **Credit Memo**.
2. Under **Lines to credit (none: all)**, tick the lines to reverse, or tick none to credit the whole invoice.
3. Say **Why** and click **Make the Credit Memo**.

The credit memo is a new draft that goes through the same review and approval as an invoice.

## Accounting sync {#accounting-sync}

Approved invoices and credit memos are created in your accounting system by its pack: [QuickBooks Online](quickbooks.md) or [Xero](xero.md). Follow that page to connect it first. Then:

1. In **Settings → Billing → Accounting sync**, set the **Accounting system** to `quickbooks` or `xero`. Leave **On** ticked, and tick **Sync each invoice as soon as it's approved** if you want that; otherwise you sync each one with **Sync Now**.
2. Go to **Business → Billing → Accounting** and match things in the **Matching** card:
   - **Customers:** each client to its customer. A client without its own match uses the nearest client above it.
   - **Items:** products and kinds of line (time, recurring, project, product, expense, manual) to items, plus **Anything else (the default item)**.
   - **Tax codes:** each tax code on your lines, plus **Lines without a tax code**.
   - **Classes** (tracking categories in Xero): optional, per client or **Every client (the default class)**.
   - **People (suppliers)** and **Expense accounts:** for paying back [expenses](expenses.md#paying-expenses-back).
3. Pick each match from the list and click **Save**. The lists come from the pack's **Fetch lists** workflow; if a list is empty, run that workflow, or type the ID.

<Screenshot alt="Business → Billing → Accounting: the line 'Approved invoices sync to quickbooks as soon as they are approved', and the Matching card on its Customers tab, each client with a dropdown of QuickBooks customers and a Save button" />

### Follow an invoice's sync

The invoice's **Accounting** card shows **Syncing**, **Synced** (with the number in your accounting system and an **Open in** link), or **Sync failed** with the accounting system's reason.

An invoice with an unmatched client or item fails straight away and says what to match.

### Fix sync errors

Failed invoices are listed under **Business → Billing → Accounting → Sync Errors**, and the **Accounting** button on **Business → Billing** shows how many there are.

1. Read the reason, for example a missing match or "Duplicate Document Number Error".
2. Fix the cause: add the match, or correct it in the accounting system.
3. Click **Retry**, or **Retry the Sync** on the invoice.

## Payment status and credit hold {#payment-status-and-credit-hold}

Each accounting pack checks every hour what's still owed on synced invoices that aren't paid:

- The invoice's **Accounting** card shows what's due, or that it's **Paid** and when.
- **Business → Billing → Accounting → Receivables** lists each client's balance, how much is overdue and their oldest overdue invoice.
- The first check also fetches the client's view-and-pay link for the client portal.

### Credit hold

To flag clients who fall behind, set either threshold in **Settings → Billing → Accounting sync**:

- **Credit hold after (days overdue)**: a client with an invoice this late goes on credit hold.
- **Or when overdue passes**: an overdue total.

Leave both empty for no credit holds. When a client goes on hold, Huxley sends the `company.credit_hold` event, and `company.credit_hold_released` once they're back under (both with `orgId`, `name`, `balance`, `overdue`, `oldestDue` and `reason`). With the built-in **Credit hold notices** pack (installed for you when the module is turned on), the client's account managers and the people who run billing for it (`billing:write`) are told both times. Copy its workflow to do more: flag the client's tickets or hold new orders. See [Packs](packs.md#built-in-packs).

## Payroll export

With the [Workforce](workforce.md) module on, people with `workforce:manage` export approved timesheet time and approved time off for payroll from **Business → Finance → Payroll Export**, or the **Payroll Export** button on **Billing**. See [Timesheet settings and payroll](workforce.md#timesheet-settings-and-payroll).

## What clients see in the portal

With the client portal on, client approvers and admins see **Invoices** in the [portal](portal.md): what's been sent, whether it's **Due**, **Overdue**, **Paid** or a **Credit**, and a **PDF** of each. When your accounting system provides a pay link, there's a **Pay** button.

## Reports

The prebuilt **Finance** dashboard, under **Home → Reports & Dashboards**, shows:

- what was billed in the range, by month, kind of line and client;
- what's owed and overdue, with aging;
- how much billable time has been billed.

Build your own from the `invoices` and `invoice_lines` sources. The `time_entries` source has a `billed` field. See [Reports](reports.md).

## For administrators

### Billing settings

In **Settings → Billing** (needs **keep billing settings**, `billing:configure`), for each provider:

- **Default hourly rate**: for time no agreement prices.
- **Currency**.
- **Payment terms (days)**: invoices are due this many days after they're approved.
- **Bill only time on approved timesheets**: billing runs and [agreement usage](agreements.md) count only time on approved timesheets. This is the only place it's set; **Settings → Timesheets** links here.

The same page holds **Accounting sync** (above), **Invoice PDF** (below) and **Invoice Review**.

### Change how invoices look {#invoice-pdf}

Invoice and credit memo PDFs (downloads, the portal and emailed invoices) use a template. Huxley's built-in one shows your logo and brand name, who it's from and who it's billed to (each organization's primary site address, from its company details), the issue and due dates, the lines, the total and the invoice's notes.

To change it, go to **Settings → Billing**. The **Invoice PDF** card shows the template each provider uses: **Built in**, **Customized** (chosen at that provider) or inherited from the organization above.

1. Click **Customize**. Huxley copies the template in use, uses the copy for that provider's invoices and opens it in the [report designer](reports.md#create-a-report). Invoices look the same until you publish a change.
2. Change it: add or move blocks, change the wording, add your bank details or payment terms in a **Text** block. The side panel's **Fields** list shows what you can use, such as `{{ record.dueOn }}` or `{{ org.address | lines }}`; click one to copy it.
3. Check it in **Preview**. It shows a sample invoice; pick one of your latest invoices under **Preview With** to see a real one.
4. Click **Save Draft**, then publish it. From then on, invoice PDFs for that provider's clients use it.

Afterwards the card's **Edit Template** opens it again. **Use Another Template** picks any published invoice report at that provider or above, and **Reset to Default** goes back to the one above (or the built-in one). A client can have its own invoice template: open the client, go to its **PDF Templates** tab and click **Customize** on the **Invoice PDF** card (the same card, for that client only). The tab shows to people who can manage reports at that client.

Changing templates needs permission to manage reports (`report:manage`). Huxley doesn't calculate tax: lines carry their tax code (`row.taxCode`) and your accounting system works out the tax.

### Invoice review rules

Review rules are kept at the top organization. In **Settings → Billing → Invoice Review**, click **New Rule**:

1. Give it a **Name**.
2. Choose when an invoice **Needs review when**: **A line was changed by hand**, **Every invoice**, **Total above (amount)**, **Total moved more than (%) from the client's last**, **The client's first invoice**, **Credit memos**, or **An expression is true** (for example `invoice.total | float > 10000`).
3. Fill in the **Amount**, **Percent** or **Expression** if the rule needs one.
4. Under **Reviewed by**, list reviewers as `role:<key>`, `team:<id>` or `user:<id>`, separated by commas. The first decision counts.
5. Click **Save**.

Reviews run through the built-in **Invoice review** pack: its **Review invoices before they go out** workflow asks the reviewers, and **Tell the submitter how an invoice review went** tells whoever submitted the invoice. Copy or change either in the workflow editor, for example to tell the client's account manager too. Huxley installs the pack at the top organization, with its triggers on, when **Invoicing** is turned on, so there's nothing to do. If it's been taken away since (a workflow of it archived, unpublished or its trigger switched off), **Business → Billing** says **Invoice review isn't set up**: people who can install packs click **Install** there to put it back. See [Packs](packs.md#built-in-packs).

### Permissions

| Permission | What it allows |
| --- | --- |
| `billing:read` | See invoices, billing runs, what's unbilled and receivables. |
| `billing:write` | Run billing, edit, hold, void and mark invoices sent, sync them, and make credit memos. |
| `billing:approve` | Approve invoices. |
| `billing:review:override` | Approve an invoice that needs review without one (recorded). |
| `billing:configure` | Keep billing settings and accounting matches, and, at the top organization, the review rules. |

Commenting on an invoice needs `billing:write`, or being a reviewer of its open review.

## Technical details

### Events

For workflows:

- `invoice.created` (a draft from a billing run, or a credit memo: `kind` is `invoice` or `credit_memo`), `invoice.approved`, `invoice.sent`, `invoice.voided`, each with `invoiceId`, `reference`, `kind`, `orgId`, `client`, `status`, `currency`, `total` and `link`.
- `billing_run.completed`, with `runId`, `orgId`, `from`, `to` and how many `invoices` it made.
- Review: `invoice.submitted_for_review` (with the reasons, the reviewers, what changed and the client's previous total), `invoice.review_approved`, `invoice.changes_requested`, `invoice.rejected` (each with the reviewer as `by`, their `comment`, and `submittedById`, who submitted it; `invoice.submitted_for_review` has `submittedById` too). The `core.invoice.review` step records a decision.
- Accounting sync: `invoice.sync_requested` (the prepared invoice, for sync packs), `invoice.synced`, `invoice.sync_failed`. A sync pack reports back with the `core.invoice.sync_result` step.
- Payment status: `invoice.paid`, `company.credit_hold`, `company.credit_hold_released`. Workflows read unpaid invoices with `core.invoice.unpaid` and record status with `core.invoice.status`.

Workflows can also run billing (`core.billing.run`), submit an invoice for review (`core.invoice.submit_for_review`) and send one to accounting on a condition (`core.invoice.request_sync`). See [Workflows](workflows.md#billing-and-expenses).

Any accounting system can be added the same way: a pack whose workflow handles `invoice.sync_requested` and reports back with `core.invoice.sync_result`, and whose target name you set as the **Accounting system**.

### API

See the [API reference](https://docs.usehuxley.io/api/reference/). The main endpoints:

| Endpoint | What it does |
|---|---|
| `GET /api/v1/billing/unbilled` | What's ready to bill in a period. |
| `GET`, `POST /api/v1/billing/runs` | List billing runs, or run billing. |
| `POST /api/v1/billing/runs/{id}/approve` | Approve a run. |
| `GET /api/v1/invoices`, `GET`, `PUT /api/v1/invoices/{id}` | List, read and edit invoices. |
| `POST /api/v1/invoices/{id}/approve`, `/hold`, `/void`, `/sent`, `/credit`, `/sync`, `/review` | Act on an invoice. |
| `GET /api/v1/invoices/{id}/pdf` | The invoice as a PDF. |
| `GET`, `PUT /api/v1/billing/settings`, `/billing/sync-settings` | Billing and accounting sync settings. |
| `/api/v1/billing/review-rules` | Review rules. |
| `/api/v1/billing/mappings`, `/billing/mappings/options` | Accounting matches and the lists to pick from. |
| `GET /api/v1/billing/sync-queue`, `/billing/receivables` | Sync errors and receivables. |

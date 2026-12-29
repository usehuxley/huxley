# Expenses

Expenses is where you record what you spend and the miles you drive for work, attach receipts, and send them for approval. Approved expenses are paid back to you and, where they're billable, charged to the client on their next invoice.

**Who this is for:** anyone who spends money or drives for work (logging expenses), team leads and managers (approving expense reports), and finance staff (paying people back and importing company card charges).

**Before you start:**

- The **Expenses** module must be on.
- To log your own expenses you need **log expenses** (`expense:write`). Technicians have it.
- To see everyone's expenses you need **view all expenses** (`expense:read`).
- To approve reports, pay people back and import card charges you need **approve expense reports** (`expense:approve`).

## Log an expense

You can log an expense from **Business → Expenses**, or from the **Expenses** card on a ticket or project, which fills in where it belongs.

1. Go to **Business → Expenses** and click **Log an Expense**. (On a ticket or project, click **Log** in its **Expenses** card.)
2. Choose the **Category**, the **Day** (within the past year) and say **What for**.
3. For an amount spent, enter the **Amount (tax included)**, **Of which tax** and the **Vendor**. For mileage, enter the **Distance** and the **Unit** (**Miles** or **Kilometers**) instead.
4. Add the **Receipt**: a photo (JPEG, PNG, GIF, WebP or HEIC) or a PDF. You can also add it later.
5. Under **For**, choose what the expense is against (when you log from **Business → Expenses**):
   - a **client**, when the cost was for them;
   - your MSP, for an **internal** expense.

   From a ticket, the expense goes against the ticket (its client, and its project if it's a project task). From a project you can also pick a **Phase**, or leave it as **The whole project**.
6. Check **Bill the client** and **Pay me back**. The category sets both, and you can change them here.
7. Click **Log It**.

Mileage is the distance times the mileage rate in effect on that day.

<Screenshot alt="The Log an expense dialog filled in for a hotel: Category Travel and lodging, Day, What for, Amount (tax included), Of which tax, Vendor, a receipt file chosen, For set to a client, and Bill the client and Pay me back ticked" />

### Policy flags

Two warnings can appear on an expense:

- **Over the limit**: the amount is more than the category allows.
- **No receipt**: the category needs a receipt and there isn't one yet.

They don't stop you submitting, but your approver sees them.

### Change or delete an expense

You can change or delete your expenses while they're **Draft** or **Sent back**. To add a receipt later, click **Add receipt** on the expense.

## Let Huxley read your receipt

With the **Receipt reading** pack (installed when Expenses is turned on) and an AI provider set up, Huxley's AI reads each receipt you add: the total, tax, currency, date and vendor.

What it read appears under the expense as **From the receipt: …**. Click **Use These** to copy it into your draft. Nothing changes until you do. If the receipt couldn't be read, the expense says **The receipt couldn't be read.**

## Submit expenses for approval

When you have drafts, **Business → Expenses** shows a **Submit for Approval** card.

1. Untick any expenses you don't want to send yet. Expenses that were sent back are included too.
2. Optionally give the report a **Title**, for example "November" or "Acme trip".
3. Click **Submit**.

Your expenses are bundled into an **expense report** (numbered `EXP-<n>`) and sent to the leads of your teams, or to administrators if your teams have no lead. You're told when they decide.

Follow your reports under **Business → Expenses → Reports**. Their status is **Waiting for approval**, **Approved**, **Changes asked for**, **Rejected** or **Paid back**.

Use the **Status** filter on **Business → Expenses** to see your expenses by **Draft**, **Submitted**, **Approved**, **Sent back** or **Reimbursed**.

## Approve an expense report

When someone on your team submits a report, you're notified.

1. Open the report from the notification, or from **Business → Expenses → Reports**.
2. Check the totals, what's to be paid back, any policy flags (for example "1 over the limit"), and each expense with its receipt.
3. In **Your Decision**, optionally write what should change or why, then click:
   - **Approve** to approve and lock the expenses;
   - **Ask for Changes** to send them back to be fixed and submitted again;
   - **Reject** to send them back and close the report.

Use the report's **Comments** card to discuss it: type a comment and click **Comment**. Comments reach the person who submitted it and anyone mentioned.

<Screenshot alt="An expense report page, EXP-12, waiting for approval: totals and a '1 over the limit' badge, the Your decision card with a comment box and Approve, Ask for Changes and Reject buttons, the list of expenses and the Comments card" />

<Video title="Logging and approving an expense" summary="45–60s: log a mileage expense and a hotel with a receipt, submit both as 'Acme trip', then as the team lead open the report from the notification and Approve it" />

## Paying expenses back {#paying-expenses-back}

Once a report is approved, finance staff (with `expense:approve`) see a **Paying It Back** card on it. Either:

- **Send to Accounting** creates a **bill** to the person, as a supplier, in QuickBooks Online or Xero. It has one line per expense to be paid back, on the expense account for its category. The card then shows the bill's number and an **Open It** link. If sending fails, the card shows why; fix it and click **Try Again**.
- **Mark Paid Back** marks the report and its expenses as paid back, for when you pay outside the accounting system.

To pay through payroll or a bank upload, go to **Business → Expenses → Reports** and click **Export Approved Expenses (CSV)**. It downloads everything still to be paid back on approved reports.

Before **Send to Accounting** works, someone must match people and categories in **Business → Billing → Accounting**: on **People (suppliers)**, each person to their supplier; on **Expense accounts**, each category to an account, plus **Any other category (the default account)**. A report with expenses in more than one currency, or an unmatched person or category, fails with the reason.

## Company card charges

**Business → Expenses → Card Charges** lists company card charges and matches them to expenses, so the same spend isn't paid back twice.

### Import charges (finance staff)

1. Download a CSV from your bank. It needs **date**, **description** and **amount** columns, and can have **merchant**, **currency**, **card**, **transaction id** and the **cardholder's email**.
2. In the **Import** card, choose the file (and whose cards they are, if you have more than one provider) and click **Import**.

Charges already imported (by transaction id) are skipped. Each new charge is matched to the cardholder's expense when exactly one expense has the same amount and currency within three days and no charge yet.

### Deal with your own charges

Filter the list by **Unmatched**, **Matched** or **Ignored** and click **Show**. For a charge on your card that matches nothing:

- Pick a category and click **Log as My Expense**. It becomes an expense that isn't paid back to you, since the company already paid.
- Or click **Ignore**. **Restore** brings it back.

A wrong match can be undone with **Unmatch**.

## How expenses are billed

After their report is approved, **billable** expenses go on the client's next invoice:

- Each expense is one line, for example "Travel and lodging: Hotel (2026-11-20)", at its amount plus the category's markup.
- Each is billed once. Voiding the invoice makes it billable again.
- Expenses on fixed-fee or milestone projects are part of the fee and aren't billed separately.
- **Business → Billing** shows unbilled expenses in their own column.

A project's **Billing** card has an **expense budget**, and the project shows what's been spent against it: expenses submitted, approved or paid back. See [Invoicing](billing.md) and [Projects](projects.md).

## Reports

The prebuilt **Expenses** dashboard, under **Home → Reports & Dashboards** (needs `expense:read`), shows what was spent, what's to be billed and what's to be paid back, by person, category, client and project. The `expenses` source has the details for your own reports. See [Reports](reports.md).

## For administrators

### Expense categories

Categories decide how each kind of expense is treated. Keep them with the **Expense Categories** button on **Business → Expenses** (needs **keep expense settings**, `expense:configure`, at the top organization).

1. Click **Expense Categories**, then **New Category** (or **Edit** next to one).
2. Set the **Name** and the **Kind**: **An amount spent** or **Mileage**.
3. Set the **Markup %** added when it's billed, and **Flag over**: the amount above which entries are flagged **Over the limit**.
4. Tick the defaults: **Billed to the client**, **Paid back**, **Needs a receipt**. Untick **In use** to retire a category.
5. Click **Save**.

Huxley starts with these categories: **Mileage**, **Parts and supplies**, **Travel and lodging**, **Meals**, **Software and subscriptions** and **Other**. Mileage, parts and travel are billed by default.

<Screenshot alt="The Expense Categories page listing the six starting categories with their kind, markup and flags, and the New Expense Category dialog open showing Name, Kind, Markup %, Flag over and the Billed to the client, Paid back, Needs a receipt and In use checkboxes" />

### Mileage rates

Set mileage rates under **Settings → Mileage Rates** (needs `expense:configure`).

1. Enter the **Rate**, choose **Per** mile or kilometer, the **Currency**, and the day it applies **From**.
2. Click **Set the Rate**.

A new rate takes over from its day; earlier mileage keeps the rate that applied then. **Remove** deletes a rate. The starting rate is 0.70 USD a mile.

### Approval and receipt reading

Expense approval and receipt reading run through built-in packs. The **Expense approval** pack's **Approve expense reports** workflow asks for the decision, and **Tell people how their expense report went** tells the person; change either in the workflow editor. Huxley installs both at the top organization, with their triggers on, when **Expenses** is turned on. If one has been taken away since, the **Expenses** page says it isn't set up (for example **Expense approval isn't set up**), and people who can install packs click **Install** there to put it back. Receipt reading uses your organization's AI provider (see [AI](ai.md)). See [Packs](packs.md#built-in-packs).

To send approved reports to accounting without a click, add a workflow on `expense_report.approved` with the **Send an expense report to accounting** step (`core.expense.request_sync`, `report_id: {{ inputs.reportId }}`).

To make someone an approver, make them a lead of the person's team (see [Workforce](workforce.md)).

### Permissions

| Permission | What it allows |
| --- | --- |
| `expense:write` | Log your own expenses and mileage, and change your drafts. Technicians have it. |
| `expense:read` | See everyone's expenses. |
| `expense:approve` | Approve and reject expense reports, pay them back, and import card charges. |
| `expense:configure` | Keep categories, limits and mileage rates (at the top organization). |

## Technical details

### Events and steps

- Receipts: `expense.receipt_added` starts the reading; the `core.expense.read_receipt` step reads it.
- Approval: `expense_report.submitted`, `expense_report.approved`, `expense_report.changes_requested`, `expense_report.rejected` (the decisions have the report's `reference`, `title`, `userId`, the approver as `by` and their `comment`). The `core.expense.report_decide` step records a decision.
- Paying back: `expense_report.sync_requested` (for the sync packs), `expense_report.synced`, `expense_report.sync_failed`, `expense_report.reimbursed`. Sync packs report back with `core.expense.sync_result`.
- Card charges: `card_transactions.imported` carries how many were imported and matched.
- Steps: `core.expense.request_sync` sends an approved report to accounting (for example from `expense_report.approved`, to send them all without a click); `core.expense.import_card_transactions` imports card charges from a bank integration's workflow; `core.team.leads` finds a person's team leads, for a second approver or another fallback.

### API

See the [API reference](https://docs.usehuxley.io/api/reference/).

| Endpoint | What it does |
|---|---|
| `/api/v1/expenses`, `/api/v1/expenses/{id}` | List, log, change and delete expenses. |
| `POST /api/v1/expenses/{id}/receipt` | Add a receipt. |
| `POST /api/v1/expenses/{id}/apply-reading` | Use what was read from the receipt. |
| `/api/v1/expense-reports`, `/api/v1/expense-reports/{id}` | Submit and read reports. |
| `/api/v1/expense-reports/{id}/comments` | Report comments. |
| `POST /api/v1/expense-reports/{id}/sync`, `/reimbursed` | Send to accounting, or mark paid back. |
| `GET /api/v1/expense-reports/export.csv` | Approved expenses to be paid back, as CSV. |
| `/api/v1/card-transactions`, `POST /api/v1/card-transactions/import` | List and import card charges (for example from a bank integration's workflow). |
| `/api/v1/expense-categories`, `/api/v1/mileage-rates` | Categories and mileage rates. |

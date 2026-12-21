# QuickBooks Online

The QuickBooks Online pack connects Huxley's invoicing to your QuickBooks Online company. Once it's set up, approved invoices and credit memos appear in QuickBooks on their own, payments recorded in QuickBooks show up in Huxley, and approved expense reports can become bills to pay people back.

**Who this is for:** finance staff and administrators who connect Huxley to QuickBooks Online and keep the two in step.

**Before you start:**

- The **Invoicing** module must be on, and you should know how [invoicing](billing.md) works in Huxley.
- You need to install packs (`pack:install`), create connections (`connection:manage`), publish workflows (`workflow:publish`), and keep billing settings (`billing:configure`). An administrator usually has all of these.
- You need a QuickBooks Online **admin** login for the company, and an account on the [Intuit developer portal](https://developer.intuit.com).
- Your Huxley's web address must be set in the server configuration (`auth.public_url`), so QuickBooks can send you back after signing in.

## How it works

Huxley decides what to bill and drafts the invoices. When an invoice is approved, the pack creates it in QuickBooks:

- an **Invoice** (or a **Credit Memo**, for a credit memo) for the matched customer;
- one line per invoice line, with the matched item, quantity, price and tax code, and the class if you match one;
- Huxley's invoice number as the document number, the issue and due dates, the currency, and the invoice's notes as the customer memo.

QuickBooks works out the tax from the tax codes. Huxley doesn't calculate tax.

QuickBooks' number and a link to the invoice are saved on the Huxley invoice, and it's marked sent.

## Set it up

### 1. Create an app in Intuit's developer portal

1. In the [Intuit developer portal](https://developer.intuit.com), create an app with the **Accounting** scope (`com.intuit.quickbooks.accounting`).
2. Add this redirect URI to the app: your Huxley's address followed by `/integrations/oauth/callback`, for example `https://huxley.example.com/integrations/oauth/callback`.
3. Copy the app's **Client ID** and **Client secret**.

### 2. Install the pack

Install the pack at your MSP (the top organization), either way:

- **Engine → Integrations → Add Integration**, find **QuickBooks Online** in the catalog and click **Review**; or
- **Settings → Packs**, under your registry.

Check the review and click **Install**. Without access to the registry, download `huxley-quickbooks.hxpack` from [packs.usehuxley.io](https://packs.usehuxley.io) and upload it under **Settings → Packs → Install a Pack**. See [Packs](packs.md#from-a-registry).

### 3. Connect to your QuickBooks company

1. Go to **Engine → Integrations**, open **QuickBooks Online** and click **Manage**.
2. Under **Connections**, fill in the new connection:
   - **Connection name**: anything you like, for example `QuickBooks Online`. If you have more than one QuickBooks connection, choose which one the pack uses in **Settings → Packs**, under **Installed here**.
   - **Organization**: your MSP.
   - **Client ID** and **Client secret** from step 1.
   - **company**: your company (realm) ID. In QuickBooks, find it under **Settings → Additional info**.
   - Leave **host** as it is, unless you're connecting a sandbox company (see [Sandbox companies](#sandbox-companies)).
3. Click **Create Connection**, then **Sign In** next to it, and sign in to QuickBooks as an admin of the company.

The connection shows **Healthy** once it has been used successfully.

<Screenshot alt="The QuickBooks Online integration page, Connections card: a connection named QuickBooks at the MSP, and the new-connection form with Connection name, Organization, Authentication, Client ID, Client secret, company and host fields and the Create Connection button" />

### 4. Turn on the workflows

The pack installs four workflows. They arrive published, but with their automatic triggers switched off, so nothing runs until you're ready. For each one you want, open it under **Engine → Workflows**, select **Start** on the canvas, tick **Starts runs** on its trigger, and publish.

| Workflow | What it does | Trigger |
|---|---|---|
| **Fetch QuickBooks lists** | Reads your customers, items, tax codes, classes, vendors and expense accounts (up to 1,000 of each) so you can pick them when matching. | Every 24 hours |
| **Sync invoices to QuickBooks Online** | Creates approved invoices and credit memos in QuickBooks. | When an invoice is to be synced |
| **Update invoice status from QuickBooks Online** | Reads what's still owed on synced invoices. | Every hour |
| **Send expense reports to QuickBooks Online** | Creates bills for approved expense reports. | When a report is sent to accounting |

Then run **Fetch QuickBooks lists** once by hand: open it and click **Run**.

### 5. Point billing at QuickBooks and match your lists

1. In **Settings → Billing → Accounting sync**, set **Accounting system** to `quickbooks`. Tick **Sync each invoice as soon as it's approved** if you want that, and click **Save**.
2. In **Business → Billing → Accounting**, match your clients to QuickBooks customers, your products and kinds of line to items, and your tax codes, and optionally classes. See [Accounting sync](billing.md#accounting-sync).

You're ready. Approve an invoice and check its **Accounting** card says **Synced** with an **Open in** link.

<Video title="Connecting QuickBooks Online" summary="90–120s: install the pack from Add Integration, create the QuickBooks connection and sign in, switch on the four workflows, run Fetch QuickBooks lists, set Accounting system to quickbooks, match a client and an item, approve an invoice and open it in QuickBooks" />

## Reconcile day to day

- **Check for failed syncs.** The **Accounting** button on **Business → Billing** shows a count when invoices have failed. Open **Accounting → Sync Errors**, read QuickBooks' reason (for example "Duplicate Document Number Error"), fix the cause, and click **Retry**.
- **New clients and products** need matching before their invoices can sync. An invoice with something unmatched fails straight away and says what to match. If the customer or item is new in QuickBooks too, run **Fetch QuickBooks lists** first, or wait for the nightly run.
- **Payments.** Record payments in QuickBooks as usual. Every hour Huxley reads what's still due, shows it on the invoice, marks paid invoices **Paid**, and keeps **Accounting → Receivables** up to date. See [Payment status and credit hold](billing.md#payment-status-and-credit-hold).
- **Client payments online.** With QuickBooks Payments on, Huxley also fetches each invoice's view-and-pay link, and clients see a **Pay** button in the portal.
- **Don't edit a synced invoice in QuickBooks** to correct it. Make a credit memo in Huxley instead, so both stay in step.

## Pay back expenses through QuickBooks

With **Send expense reports to QuickBooks Online** switched on, **Send to Accounting** on an approved expense report creates a **bill** to the person's vendor, one line per expense to be paid back, on the expense account matched to its category.

First match each person to their vendor (**People (suppliers)**) and each category to an expense account (**Expense accounts**) in **Business → Billing → Accounting**. See [Paying expenses back](expenses.md#paying-expenses-back).

## Sandbox companies

To try it against an Intuit sandbox company:

- Set the connection's **host** to `sandbox-quickbooks.api.intuit.com`.
- Add an organization variable `quickbooks_app_host` with the value `app.sandbox.qbo.intuit.com` at your MSP, under **Engine → Variables → Add Variable**, so the **Open in** links go to the sandbox. See [Variables and secrets](workflows.md#variables-and-secrets).

## Technical details

- Pack: `huxley/quickbooks`, published by Huxley in the [pack registry](packs.md#integration-packs). Its source is in the Huxley repository under `packs/quickbooks`.
- Integration key `quickbooks`. The pack declares one connection, `quickbooks`, which each install binds to a connection of your choice (see [Packs](packs.md#connections-a-pack-needs)). Installs from before 1.2 were bound to the connection with the key `quickbooks`, if there was one.
- The sync workflow is triggered by the `invoice.sync_requested` event and reports back with `core.invoice.sync_result`. The expense workflow is triggered by `expense_report.sync_requested` and reports back with `core.expense.sync_result`. The status workflow uses `core.invoice.unpaid` and `core.invoice.status`.
- The lists are kept in the datasets `quickbooks-customers`, `quickbooks-items`, `quickbooks-tax-codes`, `quickbooks-classes`, `quickbooks-suppliers` and `quickbooks-accounts`.

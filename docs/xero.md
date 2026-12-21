# Xero

The Xero pack connects Huxley's invoicing to your Xero organisation. Once it's set up, approved invoices and credit memos appear in Xero on their own, payments recorded in Xero show up in Huxley, and approved expense reports can become bills to pay people back.

**Who this is for:** finance staff and administrators who connect Huxley to Xero and keep the two in step.

**Before you start:**

- The **Invoicing** module must be on, and you should know how [invoicing](billing.md) works in Huxley.
- You need to install packs (`pack:install`), create connections (`connection:manage`), publish workflows (`workflow:publish`), and keep billing settings (`billing:configure`). An administrator usually has all of these.
- You need a Xero login with the **Standard** or **Adviser** role in the organisation, and access to the [Xero developer portal](https://developer.xero.com/app/manage).
- Your Huxley's web address must be set in the server configuration (`auth.public_url`), so Xero can send you back after signing in.

## How it works

Huxley decides what to bill and drafts the invoices. When an invoice is approved, the pack creates it in Xero:

- an authorised **invoice** (or an authorised **credit note**, for a credit memo) for the matched contact;
- one line item per invoice line, with the matched item code, quantity, unit price and tax rate, and the tracking option if you match one;
- Huxley's invoice number, the dates and the currency, with amounts exclusive of tax.

Xero works out the tax. Huxley doesn't calculate tax. Lines carry the item code rather than an account code, so **every item you match needs a sales account in Xero**.

Xero's number and a link to the invoice are saved on the Huxley invoice, and it's marked sent.

## Set it up

### 1. Create an app in Xero's developer portal

1. In the [Xero developer portal](https://developer.xero.com/app/manage), create a **Web app**.
2. Set its redirect URI to your Huxley's address followed by `/integrations/oauth/callback`, for example `https://huxley.example.com/integrations/oauth/callback`. Once the pack is installed, the Xero integration page shows it under **Connections → Redirect URI**, with a **Copy Redirect URI** button.
3. Copy the app's **Client ID** and **Client secret**.

### 2. Install the pack

Install the pack at your MSP (the top organization), either way:

- **Engine → Integrations → Add Integration**, find **Xero** in the catalog and click **Review**; or
- **Settings → Packs**, under your registry.

Check the review and click **Install**. The review lists the connection the pack needs under **Connections It Needs**: you don't have one yet, so leave it. The pack uses the Xero connection you add next, since it's the only one. Without access to the registry, download `huxley-xero.hxpack` from [packs.usehuxley.io](https://packs.usehuxley.io) and upload it under **Settings → Packs → Install a Pack**. See [Packs](packs.md#from-a-registry).

### 3. Connect to Xero

1. Go to **Engine → Integrations**, open **Xero** and click **Manage**.
2. Under **Connections**, fill in the new connection:
   - **Connection name**: anything you like, for example `Xero`.
   - **Organization**: your MSP.
   - **Client ID** and **Client secret** from step 1.
   - **Scopes**: leave it empty to ask for the integration's scopes (offline access, accounting transactions, contacts and settings). If your Xero app was created with Xero's newer, narrower scopes, use their equivalents for invoices, credit notes, contacts and settings.
3. Click **Create Connection**, then **Sign In** next to it, and sign in to Xero. Choose the organisation to connect.

If you have more than one Xero connection, choose which one the pack uses in **Settings → Packs**: under **Installed here**, pick it next to the **Xero** pack and click **Save**.

<Screenshot alt="The Xero integration page, Connections card: a connection named Xero at the MSP showing Healthy, and the new-connection form with Connection name, Organization, Authentication, Client ID, Client secret and Scopes fields and the Create Connection button" />

### 4. Choose the Xero organisation

A Xero sign-in can reach several organisations, and every call names one.

1. Back on the Xero integration page, click **Choose Xero Organisation** under your connection.
2. Pick the organisation from the list Xero sends, and click **Save Xero Organisation**.

The connection shows the organisation's name. To switch to another, click **Change Xero Organisation**.

### 5. Turn on the workflows

The pack installs four workflows. They arrive published, but with their automatic triggers switched off, so nothing runs until you're ready. For each one you want, open it under **Engine → Workflows**, select **Start** on the canvas, tick **Starts runs** on its trigger, and publish.

| Workflow | What it does | Trigger |
|---|---|---|
| **Fetch Xero lists** | Reads your customer and supplier contacts, items with a code, tax rates, expense accounts and tracking options so you can pick them when matching. | Every 24 hours |
| **Sync invoices to Xero** | Creates approved invoices and credit notes in Xero. | When an invoice is to be synced |
| **Update invoice status from Xero** | Reads what's still owed on synced invoices. | Every hour |
| **Send expense reports to Xero** | Creates bills for approved expense reports. | When a report is sent to accounting |

Then run **Fetch Xero lists** once by hand: open it and click **Run**.

### 6. Point billing at Xero and match your lists

1. In **Settings → Billing → Accounting sync**, set **Accounting system** to `xero`. Tick **Sync each invoice as soon as it's approved** if you want that, and click **Save**.
2. In **Business → Billing → Accounting**, match your clients to Xero contacts, your products and kinds of line to items, and your tax codes to tax rates. Xero's **tracking options** are what Huxley calls **Classes**; matching them is optional. See [Accounting sync](billing.md#accounting-sync).

You're ready. Approve an invoice and check its **Accounting** card says **Synced** with an **Open in** link.

<Video title="Connecting Xero" summary="90–120s: install the pack from Add Integration, create the Xero connection and sign in, choose the Xero organisation, switch on the four workflows, run Fetch Xero lists, set Accounting system to xero, match a client and an item, approve an invoice and open it in Xero" />

## Reconcile day to day

- **Check for failed syncs.** The **Accounting** button on **Business → Billing** shows a count when invoices have failed. Open **Accounting → Sync Errors**, read Xero's validation messages, fix the cause, and click **Retry**. A common cause is an item with no sales account in Xero.
- **New clients and products** need matching before their invoices can sync. An invoice with something unmatched fails straight away and says what to match. If the contact or item is new in Xero too, run **Fetch Xero lists** first, or wait for the nightly run.
- **Payments.** Record payments in Xero as usual. Every hour Huxley reads what's still due, shows it on the invoice, marks paid invoices **Paid**, and keeps **Accounting → Receivables** up to date. See [Payment status and credit hold](billing.md#payment-status-and-credit-hold).
- **Client payments online.** Huxley fetches each invoice's online invoice link, and clients see a **Pay** button in the portal.
- **Don't edit a synced invoice in Xero** to correct it. Make a credit memo in Huxley instead, so both stay in step.

## Pay back expenses through Xero

With **Send expense reports to Xero** switched on, **Send to Accounting** on an approved expense report creates an authorised **bill** (amounts tax included) to the person's contact, one line per expense to be paid back, on the expense account matched to its category.

First match each person to their contact (**People (suppliers)**) and each category to an expense account (**Expense accounts**) in **Business → Billing → Accounting**. See [Paying expenses back](expenses.md#paying-expenses-back).

## Technical details

- Pack: `huxley/xero`, published by Huxley in the [pack registry](packs.md#integration-packs). Its source is in the Huxley repository under `packs/xero`.
- Integration key `xero`. The pack declares one connection, `xero`, which each install binds to a connection of your choice (see [Packs](packs.md#connections-a-pack-needs)). Calls send the organisation chosen on the connection in the `xero-tenant-id` header (the spec's `x-huxley-tenant`).
- Upgrading from 1.1 or earlier: the organisation in the old `xero_tenant_id` variable was copied to your Xero connection, and the install was bound to the connection with the key `xero`. You can delete the variable.
- The sync workflow is triggered by the `invoice.sync_requested` event and reports back with `core.invoice.sync_result`. The expense workflow is triggered by `expense_report.sync_requested` and reports back with `core.expense.sync_result`. The status workflow uses `core.invoice.unpaid` and `core.invoice.status`.
- The lists are kept in the datasets `xero-customers`, `xero-suppliers`, `xero-accounts`, `xero-items`, `xero-tax-codes` and `xero-classes`.

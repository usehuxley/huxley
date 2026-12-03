# Xero

The **Xero** pack (`huxley/xero`), published by Huxley in the [pack registry](packs.md#integration-packs), syncs approved invoices and credit memos to a Xero organisation (see [Invoicing](./billing.md#accounting-sync)).

## Setting it up

1. In the [Xero developer portal](https://developer.xero.com/app/manage), create a **Web app**. Add Huxley's OAuth redirect URL (shown when you add the connection) as its redirect URI.
2. Install **Xero** at your MSP, from **Integrations → From pack registries** or **Settings → Packs** (or upload its `.hxpack` there).
3. Add a connection to the **Xero** integration with key `xero` and the app's client ID and secret, then sign in. Use a Xero user with the Standard or Adviser role.

   The integration asks for offline access, accounting transactions, contacts and settings. If your app was created with Xero's newer, narrower scopes, edit the connection's scopes to their equivalents for invoices, credit notes, contacts and settings.
4. Find the organisation's tenant ID: run the integration's **listConnections** action, or use the `tenantId` Xero shows for the connection. Set it as the organization variable `xero_tenant_id` at your MSP.
5. Publish **Fetch Xero lists** and run it. It reads customer contacts, items with a code, tax rates and tracking options into datasets, then runs nightly.
6. Publish **Sync invoices to Xero**, set **Settings → Billing → Accounting sync** to `xero`, and match under **Billing → Accounting**. Tracking options are what Huxley calls classes.

## What it does

When an invoice is to be synced, the workflow creates an authorised **invoice** in Xero (or an authorised **credit note**, for a credit memo):
- the matched contact;
- one line item per invoice line, with the matched item code, quantity, unit price and tax rate, and the tracking option if one is matched;
- the invoice number;
- the dates and the currency;
- amounts exclusive of tax.

Xero's ID and number are recorded on the invoice, with a link to open it in Xero, and the invoice is marked sent. If Xero refuses it, its validation messages go to the sync error queue.

Items need a sales account in Xero, since lines carry the item code and not an account code. Xero calculates tax. Huxley doesn't.

## Payment status

Publish **Update invoice status from Xero**. Every hour it reads what's still due on synced invoices that aren't paid, and records it. The first time, it also fetches each invoice's online invoice link for the client portal. See [payment status and credit hold](./billing.md#payment-status-and-credit-hold).

## Expense reports

Publish **Send expense reports to Xero**. An approved report sent to accounting becomes an authorised **bill** (amounts tax included) to the person's contact, one line per expense to be paid back, on the expense account matched to its category. **Fetch lists** also reads contacts and expense accounts for matching. See [paying expenses back](./expenses.md#paying-expenses-back).

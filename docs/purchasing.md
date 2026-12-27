# Purchasing

Purchasing is how you buy stock and parts from vendors. You raise a **purchase order** (PO), get it approved if it's large, send it, and **receive** each delivery into stock, in full or in part.

**Who this is for:** procurement and warehouse staff who raise and receive orders, managers who approve them, and administrators who set the approval rules.

**Before you start**

- The **Inventory and procurement** module must be on. Purchasing is part of it.
- To see orders you need **view purchase orders** (`procurement:read`). Technicians and read-only users have it.
- To draft, send and receive orders you need **write purchase orders** (`procurement:write`).
- To approve orders over the threshold you need **approve purchase orders** (`procurement:approve`).
- Order amounts are costs, so you need **see costs** (`cost:read`) to see prices and totals, and to change order lines.
- The vendor must be in the [vendors directory](vendors.md), and stocked items must be set up in [Inventory](inventory.md).

## Find an order

Go to **Business → Purchasing**. The list shows each order's number (PO-*n*), vendor, **Status**, where it's delivered (**Deliver to**), **Total** and when it was **Updated**. Use **Search orders** (PO number or vendor) and the **Status** filter:

| Status | What it means |
| --- | --- |
| **Draft** | Being written. The only stage where it can be changed. |
| **Waiting for approval** | Submitted, over the approval threshold. |
| **Approved** | Ready to send to the vendor. |
| **Ordered** | Sent to the vendor. |
| **Partly received** | Some of it has arrived. |
| **Received** | Everything has arrived. |
| **Cancelled** | Called off before anything arrived. |

## Raise a purchase order

1. On **Business → Purchasing**, click **New Order**.
2. Choose the organization it's **Bought by** and the **Vendor**, then click **Start the Order**.
3. On the order page, set where to **Deliver to**, when it's **Expected**, and any **Notes for the Vendor**.
4. Add lines:
   - **Add a stocked item…** adds an inventory item. Its catalog cost fills in, and you can change it.
   - **Line** adds a line of your own, such as shipping.
   - Set each line's **Quantity** and **Unit cost**.
5. Click **Save**, then **Submit**.

If the total is over the approval threshold, the order waits for approval. Otherwise it's approved straight away.

**To throw away a draft,** click **Delete Draft** on it and confirm. Only drafts can be deleted; cancel an order that's gone further.

<Screenshot alt="A draft purchase order: Vendor, Deliver to, Expected and Their reference fields, three lines with Quantity and Unit cost, the Total, and the Save and Submit buttons at the top" />

## Approve or send back an order

Orders over the threshold show **Waiting for approval**. The people who may approve the order are told, with a link to it. If you have `procurement:approve`, open the order (or the approval, under **Approvals**) and:

- click **Approve**, or
- click **Send Back**, say **What should change**, and click **Send Back**. The order returns to draft with your note shown at the top, and the person who raised it can fix and resubmit it.

Whoever submitted the order is told how it went.

If your administrator has turned off self-approval, you can't approve an order you submitted yourself, and you aren't asked to.

**To change an order that's waiting for approval,** click **Recall to Change It** on it (needs `procurement:write`). It goes back to draft, and its approval is cancelled: it shows as **Cancelled** under **Approvals**, and the approval workflow's run stops. Change it and submit it again. Cancelling a waiting order with **Cancel Order** cancels its approval the same way.

### The approval workflow {#approval-workflow}

Asking for approval is the **Approve purchase orders** workflow in the built-in **Purchase approvals** pack. Huxley installs the pack when inventory is turned on. It:

1. asks the people who may approve the order (`procurement:approve` at its organization) in an approval step;
2. applies their decision with the `core.purchase_order.decide` step;
3. tells the submitter, in a second workflow.

While the workflow waits, the order's **Approve** and **Send Back** buttons decide its approval, and the workflow applies the decision a moment later. You can change the workflow: for example, add a second approval above an amount, or approve orders to a trusted vendor automatically. Whoever approves must still hold `procurement:approve` there, and can't approve their own order if self-approval is off: a workflow that asks someone else can't widen who may approve.

If the pack is removed, orders over the threshold still wait, and anyone with `procurement:approve` can approve them on the order. Nobody is told.

## Send it to the vendor

1. Click **PDF** to download the order, and email it to the vendor.
2. Click **Mark Ordered** and, if you have it, enter **Their order reference**.

## Receive a delivery

1. Open the order and click **Receive**.
2. Choose where it's **Put into** (the location) and enter the **Delivery note** reference.
3. For each line, enter the **Quantity arrived**. For serial-tracked items type the **Serial Numbers**; for lot-tracked items, the **Lot**.
4. Click **Receive**.

Stocked lines go into inventory with the order's cost and reference. The order shows **Partly received** until everything has arrived, and **Deliveries** lists each one.

**If the rest isn't coming,** click **Close (the Rest Isn't Coming)** on a partly received order. **Cancel Order** works on any order nothing has arrived for yet.

<Video title="Raising and receiving a purchase order" summary="60s: New Order for a vendor, add two stocked items, Submit, approve it as a manager, Mark Ordered, then Receive a partial delivery and show the order as Partly received" />

### Buying for a ticket, project or sales order

Parts can be bought for a specific job. When they arrive, they're received and then set aside for that job, so they appear on its **Parts** card ready to use.

- **For a ticket or project:** on its **Parts** card, click **Order Parts**, choose the stocked **Item**, the **Vendor** and the **Quantity**, and click **Start Order**. Huxley starts a draft order with that line and opens it, so you can add to it, check the cost and submit it as usual. (You need `procurement:write`.)
- **For a sales order:** **Order What's Short** on a [sales order](sales.md#deliver-an-order) creates orders like this for you.

You can also start from the order. On a draft, a stocked line without a job has **Buy for a Ticket or Project**:

1. Click **Buy for a Ticket or Project** under the line's item.
2. Under **For a**, choose **Ticket** or **Project**.
3. Start typing. For a ticket, type its number (for example `T-1042` or just `1042`) or words from its title. For a project, type its name or its company's. Pick it from the list.
4. Click **Save** on the order.

You only find tickets and projects you can see.

On the order, such a line says what it's **For**, linking to the ticket, project or sales order. On a draft, click **×** beside it to buy the line for stock instead. Through the API, set `forRefType` and `forRefId` on a stocked line.

Until they arrive, the parts show under **On Order** on the ticket's or project's **Parts** card (see [Use parts on a ticket or project](inventory.md#use-parts-on-a-ticket-or-project)). Through the API, `GET /api/v1/purchase-orders/on-order?refType=ticket&refId=…` lists the lines still to arrive for a ticket, project or sales order.

## Reorder low stock {#reordering}

When items fall to their [reorder points](inventory.md#reorder-points), click **Reorder Low Stock** on **Business → Purchasing**. Huxley drafts one order per vendor and location for those items:

- It orders the reorder quantity, or enough to get back above the point.
- It skips quantities already on open orders.
- The vendor is the product's **Vendor** in the [catalog](catalog.md).

Items that can't be ordered are listed in the message, with why: the item isn't from the catalog, its product has no vendor picked (or only an [unmatched vendor](catalog.md#unmatched-vendors)), or its vendor is turned off. Pick or turn on the vendor and reorder again, or order them yourself.

Check the drafts, then submit them as usual.

A workflow can reorder too, with the `core.purchase_order.reorder` step, for example on `stock.low` or every Monday. The built-in **Low stock alerts** pack has one, **Reorder low stock**, with its trigger switched off: open it under **Workflows** and switch its `stock.low` trigger on to draft orders as soon as an item runs low. The drafts still need submitting.

## For administrators

### Approval threshold {#approval-threshold}

Go to **Settings → Inventory**, **Purchase Order Approval** (needs `procurement:approve`). For each organization:

- **Approve orders over**: the total above which orders need approval. Leave it empty to approve every order on submit.
- **Whoever submits an order may approve it**: on by default, so a one-person team isn't stuck. Untick it to require someone else to approve.

To have every order approved by someone other than its submitter, set the threshold to 0 and untick self-approval. Click **Save**.

| Permission | What it allows |
| --- | --- |
| `procurement:read` | See orders. Seeing vendors needs `vendor:read` (see [Vendors](vendors.md)). |
| `procurement:write` | Draft, submit, send, receive, cancel and close orders. |
| `procurement:approve` | Approve or send back orders over the threshold, and set it. |
| `cost:read` | See and write unit costs and totals. Without it, an order shows what's on it and what's arrived, but no costs. |

## Technical details

**API** (`/api/v1/purchase-orders`; see the [API reference](https://docs.usehuxley.io/api/reference/)):

- `GET` and `POST /`; `GET`, `PUT` and `DELETE /{id}` (a draft only).
- `POST /{id}/step` moves an order on (submit, approve, reject, order, close, cancel); `POST /{id}/receive` records a delivery; `GET /{id}/receipts` lists deliveries; `GET /{id}/pdf` downloads it.
- `GET /suggestions` lists what's due for reordering; an item that can't be ordered has no `vendorId` and says why in `noVendor`. `POST /reorder` drafts the orders: `{ "orders": [...], "noVendor": ["Toner at Main: no vendor picked"] }`.
- `GET` and `PUT /settings` read and set the threshold and `submitterMayApprove`.

**Events** for [workflows](workflows.md), for example to ask an approver in Teams, email the PDF to the vendor, or tell a technician their parts have arrived:

- `purchase_order.submitted` (waiting for approval), `purchase_order.approved`, `purchase_order.rejected`, `purchase_order.recalled` (back to draft before anyone decided). The payload has `approvers` (who may approve it, as `user:<id>` approval targets), `submittedBy` and `approvedBy`.
- `purchase_order.ordered`, `purchase_order.partially_received`, `purchase_order.received`
- `purchase_order.cancelled`

**Steps:** `core.purchase_order.decide` approves a submitted order or sends it back, with an approval step's decision (`approval: <step id>`) or the workflow's own (`decision: approved` or `rejected`). `core.purchase_order.reorder` drafts orders for low stock. See [workflows](workflows.md#step-types).

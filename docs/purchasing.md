# Purchasing

Purchasing is part of the inventory module (ADR-068). You raise **purchase orders** to vendors, get the larger ones approved, send them, and **receive** deliveries into stock, in full or in part.

## Vendors

Orders go to vendors in the **[vendors directory](vendors.md)** (**Business → Vendors**), which also holds vendor risk. There you keep each vendor's orders email, your account number with them, payment terms and currency. A vendor's **Purchase Orders** tab lists its orders. An order at a client marks the vendor as used by that client.

If a catalog product's **vendor** matches a directory vendor's name, low stock of that product is reordered from that vendor (see [Reordering](#reordering)).

## Purchase orders

**New Order** picks a vendor and opens the order (PO-*n*). Add **stocked items**: their catalog cost fills in, and you can change it. You can also add lines of your own, such as shipping. Then choose where it's delivered and when it's expected.

An order moves through these stages:

1. **Draft:** the only stage where it can be changed or deleted.
2. **Submit:**
   - If the total is over your **approval threshold**, it waits for someone with `procurement:approve`. They **approve** it, or **send it back** with what to change, and it returns to draft.
   - Otherwise it's approved straight away.
3. **Mark Ordered** once you've sent it. **PDF** downloads it to email to the vendor, and you can record their order reference.
4. **Receive** each delivery: the location it went to, how many of each line arrived (serial numbers for serial-tracked items, the lot for lot-tracked ones) and the delivery note. Stocked lines go into inventory as a *receive* movement, with the order's cost and reference. The order shows **Partly received** until everything has arrived.
5. **Close** a partly received order when the rest isn't coming. **Cancel** an order while nothing has arrived.

### Buying for a ticket or project

A stocked line can be bought for a ticket or project (`forRefType` and `forRefId` in the API). When it arrives, it's received and then set aside (allocated) for that job, so it shows on the job's **Parts** card ready to use.

## Approval threshold

**Settings → Inventory → Purchase order approval** (`procurement:approve`) sets, for each organization, the total above which orders need approval. Leave it empty to approve every order on submit.

The same setting says whether **whoever submits an order may approve it**. It's allowed by default, so a one-person shop isn't stuck. Turn it off to have someone else approve: an order's submitter then can't approve it, even with `procurement:approve`. To have every order approved by someone other than its submitter, set the threshold to 0 and turn self-approval off. The API is `submitterMayApprove` on `PUT /api/v1/purchase-orders/settings`.

## Reordering

**Reorder Low Stock** drafts one order per vendor and location for the items at or under a reorder point (see [Inventory](inventory.md#reorder-points)). It skips quantities already on open orders, and orders the reorder quantity, or enough to get back above the point. The API's `GET /api/v1/purchase-orders/suggestions` lists the same suggestions, including items with no matching vendor.

## Events

For workflows:

- `purchase_order.submitted` (waiting for approval), `purchase_order.approved`, `purchase_order.rejected`
- `purchase_order.ordered`, `purchase_order.partially_received`, `purchase_order.received`
- `purchase_order.cancelled`

For example, a workflow can ask an approver in Teams, email the PDF to the vendor, or tell the technician when their parts arrive.

## Permissions

| Permission | What it allows |
| --- | --- |
| `procurement:read` | See orders. Technicians and read-only users have it. Seeing vendors takes `vendor:read` ([Vendors](vendors.md)). |
| `cost:read` | See what orders cost. Every amount on a purchase order is a cost, so without it an order shows what's on it and what's arrived, but no unit costs or totals. Writing an order's lines needs it too. |
| `procurement:write` | Draft, submit, send, cancel and close orders, and receive deliveries. |
| `procurement:approve` | Approve or send back orders over the threshold, and set it. |

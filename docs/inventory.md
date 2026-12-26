# Inventory

Inventory keeps track of the parts you stock: where they are, how many are free to use, which serial numbers you hold, and every movement in and out. Technicians take parts for tickets and projects from it, and purchasing refills it.

**Who this is for:** warehouse and procurement staff who receive and move stock, technicians who use parts on jobs, and administrators who set up locations.

**Before you start**

- The **Inventory and procurement** module must be on. It needs **Contracts**, because stocked items come from the [Product catalog](catalog.md).
- To see stock you need **view inventory** (`inventory:read`). Technicians, salespeople and read-only users have it.
- To receive, move and use stock you need **move stock** (`inventory:write`). Technicians have it.
- To stock new products and set reorder points you need **configure inventory** (`inventory:configure`).
- An administrator must have set up at least one location (see [For administrators](#for-administrators)).

A few words used on this page:

- **On hand:** how many are physically at a location.
- **Allocated:** on hand but set aside for a job.
- **Available:** on hand minus allocated: what's free to use.

## Check what's in stock

Go to **Business → Inventory**. Each item shows how it's **Tracked**, and how many are **On hand**, **Allocated** and **Available**. An item at or under a reorder point anywhere shows **Low**.

- **Search items** by SKU or name.
- Filter by **Location**, or choose **Stock: Running Low** to see what needs ordering.

Click an item to see **Where It Is** (stock at each location, with lots), its **Serial Numbers** (for serial-tracked items) and every **Movement**.

<Screenshot alt="An inventory item's page: the On hand / Allocated / Available totals, the Receive, Transfer and Adjust buttons, the Where it is table with two locations and their reorder points, and the Movements list" />

## Start stocking a product

1. On **Business → Inventory**, click **Stock a Product**.
2. Choose the **Product** (a catalog product, not a service or bundle) and the organization it's **Stocked by**.
3. Choose how it's **Tracked**:
   - **By quantity**: just a count, for things like cables and screws.
   - **By serial number**: each unit by its serial. You type the serials whenever units move.
   - **By lot**: batches. You name the lot whenever stock moves, and each lot is counted separately.
4. Click **Stock It**.

**To change how an item is tracked** later, open it and click **Change Tracking** next to its SKU (needs `inventory:configure`). Pick **Track it** and click **Save**. This only works while none of it is on hand: move or adjust its stock to zero first. Its SKU and name are refreshed from the catalog at the same time.

## Receive, move and adjust stock

Open the item and use the buttons at the top. Each opens a dialog where you can also switch the **Movement**.

**Receive stock**

1. Click **Receive**.
2. Choose the **Location**, the **Quantity** (or the **Serial Numbers**, one per line, or the **Lot**), the **Unit cost** and a **Reference** such as the delivery note.
3. Click **Record**.

Deliveries against a purchase order are received from the order instead. See [Purchasing](purchasing.md).

**Transfer between locations**

Click **Transfer** (or **Move** on a location's row), choose **From** and **To**, and the quantity or serials, then click **Record**. Allocated stock can't be moved.

**Correct a count**

Click **Adjust**, choose the location and the quantity up or down, and say **Why**. For a serial-tracked item, choose the **Direction**: **Found (add)** or **Lost (write off)**.

**Other movements** (choose them under **Movement**):

- **Return from a job**: parts that come back into stock, such as an unused unit.
- **Send back (RMA)**: out to the vendor, with the **RMA number**.

The movement list is a permanent record: movements are never changed after they're made.

## Use parts on a ticket or project

Tickets and projects have a **Parts** card.

1. Click **Add Part**.
2. Choose the **Item** and where it comes **From**, then the **Quantity** (or **Serial Numbers**, or **Lot**), and an optional **Note**.
3. Choose what happens:
   - Leave **Used already (not just set aside)** unticked to **set aside** the parts. They stay on hand but are no longer available.
   - Tick it if you've already used them. They leave stock straight away.
4. Click **Add**.

When the work is done, click **Used** on a set-aside part, or **Put Back** if it wasn't needed.

Not in stock? Click **Order Parts** to buy it for this ticket or project: see [Buying for a ticket, project or sales order](purchasing.md#buying-for-a-ticket-project-or-sales-order).

Parts bought for the ticket or project that haven't arrived yet are listed under **On Order**: how many are still to come, the order's status (for example **Draft** or **Ordered**), the order number with a link to it, the vendor and the expected date. You see them if you can see purchase orders (`procurement:read`). Once they arrive, they move up to the parts set aside.

Used parts record the last cost paid, so job costing and billing can use it. A serial number's history shows which ticket it went to.

<Screenshot alt="The Parts card on a ticket with one part Set aside (showing the Used and Put Back buttons) and one part Used, and the Add a part dialog open beside it" />

## Set a reorder point {#reorder-points}

A reorder point tells Huxley when to buy more of an item at a location.

1. Open the item. On a location's row in **Where It Is**, click **Reorder Point**, or click **Set a Reorder Point at Another Location**.
2. Set **Reorder when available falls to** and **Order this many**.
3. Click **Save**.

When what's available at that location falls to the point, Huxley raises the `stock.low` event once, and the item shows **Low**. It resets when stock goes back above the point. **Reorder Low Stock** on [Purchasing](purchasing.md#reordering) uses the **Order this many** quantity when it drafts orders. With the built-in **Low stock alerts** pack (installed for you when the module is turned on), the people who draft purchase orders there (`procurement:write`) are told; without anyone who can, the people who keep reorder points (`inventory:configure`). See [Packs](packs.md#built-in-packs).

<Video title="Receiving and using stock" summary="45–60s: stock a product by serial number, receive three units, set a reorder point, then add one unit to a ticket's Parts card and mark it Used" />

## For administrators

**Turn the module on:** **Settings → Modules**, **Inventory and procurement**.

**Set up locations:** **Settings → Inventory** (needs `inventory:configure`). Click **New Location** and choose the **Organization**, **Name** and **Kind**:

- **Warehouse**, and **Bin (in a warehouse)** for shelves inside one (choose its **In warehouse**).
- **Vehicle**, with the **Technician** who drives it.
- **Client site**, for stock kept at a client, with its **Address**.

A location that has held stock can't be removed, so its history stays readable. Untick **In use** to retire it instead.

The **Purchase Order Approval** settings are on the same page; see [Purchasing](purchasing.md#approval-threshold).

| Permission | What it allows |
| --- | --- |
| `inventory:read` | See locations, items, stock, serial numbers and movements. |
| `inventory:write` | Receive, move, adjust, return and send back stock, and take parts for tickets and projects. |
| `inventory:configure` | Keep locations, which products are stocked, and reorder points. |
| `cost:read` | See what received stock cost, and record it when receiving. |

## Technical details

**API** (`/api/v1/inventory`; see the [API reference](https://docs.usehuxley.io/api/reference/)):

- `/locations` and `/locations/{id}`.
- `/items` and `/items/{id}`; `/items/{id}/reorder/{location}` for reorder points. An item's tracking can be changed while none of it is on hand.
- `/units` lists serial numbers; `/movements` lists and records movements.
- `/allocations`, with `/allocations/{id}/consume` and `/allocations/{id}/release`, for parts set aside for jobs.

**Events** for [workflows](workflows.md), for example to tell purchasing when stock runs low or bill used parts:

- `inventory.received`, `inventory.transferred`, `inventory.adjusted`
- `inventory.allocated`, `inventory.released`, `inventory.consumed`
- `inventory.returned`, `inventory.rma`
- `stock.low`, with `itemId`, `productId`, `sku`, `name`, `locationId`, `location`, `available`, `reorderPoint`, `reorderQty` and `link`

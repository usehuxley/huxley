# Product catalog

The **Catalog** is the list of what you sell: products, services and bundles of them, each with a cost and a price. Quotes, estimates, agreements, invoices and inventory all pick items from it, so you type each one once.

**Who this is for:** salespeople and anyone who picks items for quotes, and the people who keep prices and costs up to date.

**Before you start**

- The **Contracts** module must be on (it holds the catalog and agreements). It needs **Clients and contacts**.
- To see the catalog you need **view the catalog** (`catalog:read`). Technicians and read-only users have it.
- To add and change items you need **manage the catalog** (`catalog:manage`).
- To see costs you need **see costs** (`cost:read`). Without it, the **Cost** column and field are hidden.

The catalog is under **Sales → Catalog**.

<Screenshot alt="Sales → Catalog: the list of products with SKU, kind, price and cost columns, the Search the catalog box with the Kind, Category and Status filters, and the New Product button" />

## Find an item

Type part of the name, or the start of the SKU, into **Search the catalog**. Narrow the list with:

- **Kind**: **Product**, **Service** or **Bundle**.
- **Category**: the categories your items use.
- **Status**: **Offered** (the default), **Retired** or **All**.

**Clear Filters** resets them.

## Add a product or service

1. Click **New Product**.
2. Fill in:
   - **Name** and **SKU**. The SKU must be unique within its organization (ignoring case) and may use letters, digits, dots, dashes, slashes and underscores.
   - **Kind**: **Product** (something physical you might stock), **Service** (work or a subscription) or **Bundle**.
   - **Organization**, if you keep catalogs for more than one.
   - **Category**, **Vendor** and **Manufacturer part number** (all optional). Pick the **Vendor** from your [vendors directory](vendors.md): **Reorder Low Stock** and **Order What's Short** buy the product from that vendor. Picking one needs **see vendors** (`vendor:read`) too. If the vendor isn't listed, add it under **Business → Vendors** first. Saving a client's product with a vendor marks the client as using that vendor, so the client's staff see the vendor's name on it; the vendor's **Products** tab lists it.
   - **Unit**: what one of it is, such as `each`, `hour`, `month`, `user` or `device`.
   - **Cost** and **Price**, and the **Currency** (three letters, `USD` by default).
   - **Billing**: **One time**, **Monthly**, **Quarterly** or **Annual**.
   - **Description**, and whether it's **Taxable**.
3. Click **Save**.

A service priced per hour, such as *Engineer*, can be used as a **role** in a sales estimate. See [Sales and quoting](sales.md#scoping).

### Unmatched vendors {#unmatched-vendors}

Before vendors were picked from the directory, the vendor was typed as text. When Huxley moved to the directory, it linked each product to the vendor of the same name (ignoring capitals and spaces at either end) in its provider's directory. Text that matched no vendor was kept:

- The list shows **Unmatched vendor:** and the old text under the product's name.
- Opening the product shows **Unmatched vendor: … — pick one under Vendor**. Pick the vendor and click **Save**, or click **Dismiss** and **Save** to drop the old text without picking one.

Until it has a vendor, a product isn't reordered or bought automatically. **Reorder Low Stock** and **Order What's Short** list it instead, so it isn't missed.

## Make a bundle

A bundle groups other products and services, such as "New starter kit" made of a laptop, a licence and setup hours.

1. Click **New Product** and choose the **Kind** **Bundle**.
2. Under the components, choose a **Product** and its **Quantity**. Click **Add a Product** for each one more.
3. Give the bundle its own **Price**, or leave the price empty to show what its components add up to.
4. Click **Save**.

A bundle can contain products and services of its own organization, but not other bundles.

<Screenshot alt="The New product dialog with Kind set to Bundle, showing two component rows (Product and Quantity) and the Add a Product button" />

## Change, retire or delete an item

Click an item in the list to edit it, then click **Save**.

- **Retire** an item you no longer sell: untick **Offered (untick to retire it)**. It drops out of the list (choose **Status: Retired** to see it) but stays on quotes, agreements and bundles that already use it.
- **Delete** removes it for good. Only an item that no bundle contains can be deleted.

## For administrators

- Turn the catalog on under **Settings → Modules**, **Contracts**.
- Give people who keep prices `catalog:manage`, and those who should see margins `cost:read` (the built-in **Sales** role has it).
- Every change is in the audit log: `catalog_product.created`, `catalog_product.updated` (including cost, price, vendor and offered changes) and `catalog_product.deleted`.

| Permission | What it allows |
| --- | --- |
| `catalog:read` | See the catalog. |
| `catalog:manage` | Add, change, retire and delete items, with their costs and prices. |
| `cost:read` | See costs. Without it, items come without their cost in the app and the API, and saving an item keeps its cost as it was. |

## Technical details

**Money:** amounts are stored exactly, as decimals with up to four places, each with its currency. The API accepts amounts as strings (`"1149.00"`) or numbers and returns strings without trailing zeros (`"1149"`, `"22.5"`).

**API** (`/api/v1/catalog/products`; see the [API reference](https://docs.usehuxley.io/api/reference/)):

- `GET` lists items, filtered by `q` (words in the name, or the start of the SKU), `kind`, `category`, `active`, `orgId` and `vendorId`.
- `POST` adds one: `{ "orgId", "product": { … } }`.
- `GET`, `PUT` (with the `version` you read) and `DELETE` work on `/{id}`.
- A product's vendor is `vendorId`, a vendor of the product's provider; responses add its `vendorName`. `unmatchedVendor` is read-only text from before vendors were linked. Setting `vendorId` clears it, and so does `"dismissUnmatchedVendor": true`. `PUT` replaces the vendor too, so send the `vendorId` you read to keep it.

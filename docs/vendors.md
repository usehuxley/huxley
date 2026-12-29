# Vendors

**Business → Vendors** is one directory of the companies you buy from and that you and your clients depend on, such as distributors, software makers and backup providers. Purchase orders and vendor risk assessments both use it, so each vendor is entered once.

**Who this is for:** procurement staff who order from vendors, compliance staff who assess vendor risk, and account managers who want to know which clients use which vendor.

**Before you start**

- The **Inventory and procurement** module or the **Governance, risk and compliance** module must be on. The directory appears with either.
- To see the directory you need **view vendors** (`vendor:read`). To add and change vendors you need **manage vendors** (`vendor:manage`) at your MSP (the provider organization).
- The **Purchase Orders** tab needs `procurement:read` and the inventory module; the **Products** tab needs `catalog:read` and the contracts module; the **Risk** tab needs `grc:read` and the compliance module.

## Find a vendor

Go to **Business → Vendors**. Each vendor shows how many open orders you have with it, and the highest **criticality** from its risk assessments (**Critical**, **High**, **Medium** or **Low**).

- **Search vendors** by name.
- **Client** shows only the vendors that client uses.
- **Status**: **Active** (the default) or **Include Turned Off**.

<Screenshot alt="Business → Vendors: the list of vendors with open order counts and criticality badges, the Search vendors box, the Client and Status filters, and the New Vendor button" />

## Add a vendor

1. Click **New Vendor**.
2. Choose the **Organization** it belongs to (your MSP), and fill in the **Name**, **Orders email**, **Phone**, **Website** and **Currency**.
3. Click **Add It**.

Names are unique, ignoring case.

## Keep a vendor's details

Open the vendor. The **Overview** tab holds **Contact and Commercial Details**: **Name**, **Orders email** (where purchase orders go), **Phone**, **Website**, **Your account number** with them, **Payment terms** (for example "Net 30"), **Currency**, **Address** and **Notes**. Change them and click **Save**.

**Turn a vendor off:** untick **In use** and click **Save**. It drops out of lists and can't be ordered from, but its history stays.

**Remove a vendor:** click **Remove Vendor**. You can only remove a vendor with no purchase orders or risk assessments, that no [catalog](catalog.md) product is bought from; turn it off instead. A product whose vendor is turned off isn't reordered until you pick another.

## See and raise orders to a vendor

The **Purchase Orders** tab lists your orders to the vendor. **New Purchase Order** takes you to [Purchasing](purchasing.md) to raise one.

## See the products you buy from a vendor

The **Products** tab, **Catalog Products**, lists the [catalog](catalog.md) products bought from the vendor: each one's name, SKU, price (and cost, if you can see costs), and the client it belongs to when it's a client's own product rather than yours. Retired products are marked **Retired**. Click a product to find it in the catalog.

You only see the products of the organizations you have access to.

## Record which clients use a vendor

The **Clients** tab, **Clients Using It**, lists the clients that depend on the vendor. This helps when a vendor has an outage or a security incident: you can see at once who's affected.

1. Under **Client**, choose the client.
2. Click **Mark as Using It**.

**Remove** takes a client off the list. A purchase order, a risk assessment or a catalog product at a client marks the vendor as used by that client automatically, and the client stays on the list while it has any of them. Each client shows how many orders and products it has with the vendor. **Vendor Risk** next to a client opens that client's assessment.

## Assess a vendor's risk

The **Risk** tab holds each organization's risk assessment of the vendor, yours and your clients'. Pick an organization at the top to see its assessment:

- **Assessment**: the **Criticality**, **What they provide**, the **Owner**, how often to review it (**Review every (days)**), the **Data they handle**, and **Notes**. **Review due** shows when it's time; **Mark Reviewed** records the review.
- **Documents**: reports, certificates and agreements, such as a SOC 2 report, an insurance certificate or a data processing agreement, each with when it runs out.
- **Risks**: risks about this vendor in the risk register.

To start one, use **Add an Assessment**: choose **Whose vendor** (your MSP or a client), the **Criticality** and **What they provide**, and click **Add It**. Changing assessments needs **manage risks** (`risk:manage`).

For the full vendor risk process, see [Compliance](compliance.md#vendor-risk).

<Screenshot alt="A vendor's Risk tab: the organization switcher at the top, the Assessment card with Criticality, Owner and Review every (days), the Documents card with a SOC 2 report and its expiry date, and the Mark Reviewed button" />

## For administrators

**Who sees what**

- `vendor:read` sees the directory. Staff whose access is only at a client see just the vendors that client uses, with their details, not the rest of the directory.
- `vendor:manage` at your MSP adds and changes vendors and marks which clients use them.

When the directory was introduced, roles with `procurement:read` or `grc:read` were given `vendor:read`, and roles with `procurement:write` or `risk:manage` were given `vendor:manage`.

| Permission | What it allows |
| --- | --- |
| `vendor:read` | See the directory and which clients use each vendor. |
| `vendor:manage` | Keep the directory and mark which clients use each vendor. |
| `procurement:read` | See the **Purchase Orders** tab. |
| `catalog:read` | See the **Products** tab. |
| `grc:read` | See the **Risk** tab. |
| `risk:manage` | Add and change risk assessments and their documents. |

## Technical details

**API** (see the [API reference](https://docs.usehuxley.io/api/reference/)):

- `GET /api/v1/vendors` (`q`, `all`, `clientId`) and `POST /api/v1/vendors` (`{ "orgId", "vendor" }`, where the organization is a provider).
- `GET`, `PUT` and `DELETE /api/v1/vendors/{id}`.
- `GET` and `POST /api/v1/vendors/{id}/clients` (`{ "orgId" }`), and `DELETE /api/v1/vendors/{id}/clients/{orgId}`.

**Audit events:** `vendor.created`, `vendor.updated` (with each changed field, before and after), `vendor.deleted`, `vendor.client_added` (with `"automatic": true` when a purchase order, risk assessment or catalog product marked the client) and `vendor.client_removed`.
**Events** for [workflows](workflows.md): `vendor.created` and `vendor.updated` (with `changes`), with `vendorId`, `name`, `active`, `email`, `website`, `accountNumber` and `link`, and `vendor.client_added` (`vendorId`, `name`, `clientId`, and `automatic` when a purchase order, risk assessment or catalog product marked the client). For example, start a vendor review when a client starts using one.

**Workflow steps:** **Find vendors** (`core.vendor.find`) and **Add or update a vendor** (`core.vendor.upsert`, at a provider; for imports from accounting, say). See [Workflows](workflows.md).

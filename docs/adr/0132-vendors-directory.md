# ADR-132: One vendors directory for purchasing and vendor risk

- **Status:** Accepted
- **Date:** 2026-12-15
- **Supersedes:** the "apart from purchasing vendors" part of ADR-106

## Context

Huxley had two vendor records. **Purchasing vendors** (`procurement_vendors`, ADR-068) were the MSP's suppliers: account number, orders email, currency, payment terms, purchase orders. **GRC vendors** (`grc_vendors`, ADR-106) were kept per organization, the MSP's or a client's: criticality, data handled, owner, review interval, documents and risks. The same company (Microsoft, a backup provider) was typed again for purchasing and for each client's vendor risk register, and nothing connected them.

The product owner asked for a dedicated vendors section that feeds vendor risk and ordering (sc-121), and decided:

- one shared **Vendors** directory, which purchasing and vendor risk both point at;
- a directory vendor can be **marked as used by specific clients**, and a client's vendor risk register picks from the directory;
- only **purchase orders** reference vendors (quotes and products don't).

## Decision

**The directory** (`vendors`, renamed from `procurement_vendors`) belongs to a **provider organization**: name (unique within the provider, ignoring case), website, orders email, phone, address, your account number, currency, payment terms, notes, and *in use*. It's a top-level **Vendors** section in the web app, with a page per vendor: **Overview** (contact and commercial details), **Purchase Orders**, **Clients** (which clients use it) and **Risk** (its vendor risk assessments). It shows when the inventory or grc module is on.

**Clients using a vendor** (`vendor_clients`: vendor, client organization) say which clients depend on it. The client must be below the vendor's provider. Adding a vendor risk assessment or a purchase order at a client marks the vendor as used by that client, and the mark can't be removed while either exists.

**Vendor risk assessments** stay in `grc_vendors`, which now means "this organization's assessment of a directory vendor": `vendor_id` points at the directory, one assessment per organization and vendor. Name and website come from the directory; criticality, what they provide (for this organization), data handled, owner, status, review interval, documents and risks stay on the assessment, so each client's risk data stays its own. Risks still name an assessment (`grc_risks.vendor_id`). The API is unchanged in shape (`/api/v1/grc/vendors`), except that creating one takes `vendorId` (a directory vendor) or, as before, a `name` (and `website`), which finds the provider's directory vendor by name or adds it. Name and website are changed in the directory.

**Purchase orders** reference directory vendors (`procurement_orders.vendor_id`). A vendor can be ordered from by its provider and the organizations below it. Low stock and sales orders still match a catalog product's vendor text to a directory vendor by name.

**Access.** Two new permissions: **`vendor:read`** (see the directory and which clients use a vendor) and **`vendor:manage`** (keep it, and mark clients), both checked at the vendor's provider organization. Every role that held `procurement:read` or `grc:read` gets `vendor:read`, and every role with `procurement:write` or `risk:manage` gets `vendor:manage`, so nobody loses what they could do. Purchase orders keep `procurement:*`; assessments keep `grc:read` and `risk:manage` at the assessment's organization, exactly as before.

Row-level security: a directory vendor is readable when its provider is in scope **or** it's used by an organization in scope. Staff scoped to one client therefore see the vendors that client uses, and that client's assessments, documents and risks as before, but not the rest of the provider's directory. Only the provider's scope can change directory rows. Because a client-use row is what makes a vendor readable from a client, the database itself (a trigger on `vendor_clients`, reading the vendor outside row-level security) refuses a link unless the vendor belongs to the provider above the client, whatever the session's scope. Vendor risk isn't shown in the client portal (it wasn't before either).

**Migration.** `procurement_vendors` keeps its rows and ids (purchase orders don't move). A vendor held at a client moves to the client's provider and is marked as used by the client. Vendors with the same name (ignoring case) under one provider are merged, their orders moved to the one kept. Each GRC vendor is matched by name to its provider's directory vendor, or becomes one (with its website); one at a client marks the vendor as used by that client. Two GRC vendors with the same name in one organization are merged, keeping the older one's details and moving the other's documents and risks to it.

## Consequences

- A vendor is typed once; each client's vendor risk register picks it from the directory, and the vendor's page shows its orders, the clients that use it and every assessment.
- Reminders (`core.grc.vendor_reviews`, `vendor.review_due`, `vendor_document.expiring`) are unchanged, and link to the vendor's **Risk** tab (Compliance reminders pack 1.3.1).
- The **Purchasing → Vendors** and **Advisory → Vendor Risk** pages are gone: **Vendors** replaces the first, and **Vendors → Risk Register** (still under Advisory → Compliance) lists every assessment most critical first, as Vendor Risk did.
- A vendor's account number and terms are visible to client-scoped staff of a client that uses it. Hiding commercial fields per field is left for later if it's needed.
- Quotes and products don't reference vendors; the catalog's vendor stays text, matched by name.

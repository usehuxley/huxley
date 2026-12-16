# Vendors

**Business → Vendors** is one directory of the companies you buy from and that you and your clients depend on (ADR-132). It's there when the inventory or grc module is on. Purchase orders and vendor risk both point at a directory vendor, so a vendor is typed once.

A vendor belongs to your MSP (the provider organization) and has:

- its name (one per name, ignoring case), website, orders email, phone and address
- your account number with them, payment terms and currency
- notes, and whether it's **in use** (turned-off vendors drop out of lists and can't be ordered from)

Each vendor's page has four tabs:

- **Overview:** the contact and commercial details. A vendor with purchase orders or risk assessments can't be removed; turn it off instead.
- **Purchase Orders:** orders to it (see [Purchasing](purchasing.md)).
- **Clients:** the clients that use it. **Mark as Using It** adds one. Adding a purchase order or a risk assessment at a client marks the vendor as used by that client, and a client stays marked while it has either.
- **Risk:** each organization's vendor risk assessment of it, yours and your clients', with documents and risks (see [Compliance](compliance.md#vendor-risk)). **Add an Assessment** starts one for your MSP or a client.

The list filters by name and by client (the vendors a client uses), and shows each vendor's open orders and the highest criticality among its assessments.

## Who sees what

- `vendor:read` sees the directory. Staff whose access is only at a client see the vendors that client uses, with their details, and not the rest of the directory.
- `vendor:manage` at your MSP keeps vendors and marks which clients use them.

Roles that had `procurement:read` or `grc:read` were given `vendor:read`, and roles with `procurement:write` or `risk:manage` were given `vendor:manage`.

## API

- `GET /api/v1/vendors` (`q`, `all`, `clientId`), `POST /api/v1/vendors` (`{ "orgId", "vendor" }`, a provider organization), `GET`, `PUT` and `DELETE /api/v1/vendors/{id}`.
- `GET /api/v1/vendors/{id}/clients`, `POST /api/v1/vendors/{id}/clients` (`{ "orgId" }`) and `DELETE /api/v1/vendors/{id}/clients/{orgId}`.

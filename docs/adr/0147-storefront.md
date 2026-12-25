# ADR-147: A portal storefront whose requests become opportunities

- **Status:** Accepted (implementer's design)
- **Date:** 2026-12-24

## Context

Clients should be able to ask, from the portal, to have things quoted: real catalog products, or generic things ("a new starter laptop", "a firewall refresh") the MSP sells without a fixed SKU, grouped in categories and subcategories. Estimated prices should be shown or hidden, and a request should become a sales opportunity for the client (sc-316). Huxley already has the product catalog (ADR-063/064 era), opportunities with stages, quotes with portal acceptance (ADR-065), the portal's module toggles and account roles (ADR-040), and per-client module narrowing (ADR-017). It has no price books.

## Decision

- **A `storefront` module** (requires `sales` and `portal`), turned on for the instance (and narrowed for provider orgs) like any module. There is one storefront per instance. Module narrowing is per provider org, not per client, so the storefront's own settings say which clients it's **offered to**: every client (the default) or chosen ones (and their sub-organizations). Elsewhere the portal shows no storefront.
- **Instance-wide settings, categories and items**, like sales stages, managed with `sales:configure` under **Sales → Storefront**:
  - Settings: the clients it's offered to, show estimated prices (default on), the currency of generic items and of the opportunities made, whether client users may request (approvers and admins always may), whether clients may describe something unlisted, an intro shown in the portal, the default owner and a team to tell.
  - Categories, with subcategories one level down (two levels, as the story asks; more depth makes the portal harder to browse for little gain). A category with items or subcategories can't be deleted.
  - Items are a **catalog product** (whose name, description, unit, billing and price fill anything the item leaves blank) or a **generic item** (a name, description, optional estimated price or price range, billing, unit). Each item can **show, hide, or inherit** the price setting, can be turned off, has an optional image (PNG, JPEG, WebP or GIF up to 5 MB, sniffed from its bytes, kept in file storage and served with `nosniff` and a sandboxing CSP), and can be **limited to some clients** (and their sub-organizations). Items whose product is inactive or deleted don't show.
- **Prices shown are estimates, never costs.** The portal gets an item's price only when it shows; a bundle's estimate is its components' prices, as quotes compute it. Client-specific pricing waits for price books.
- **Requests.** The portal sends lines (item, quantity, note), an optional unlisted request and a note. The request keeps its lines as the items were (name, unit, billing, estimate, whether the estimate was shown) and opens an **opportunity** for the client in the first open stage: source `Storefront`, the requester as contact, the estimate as amount (one-time) and recurring (per month), in the storefront's currency (lines priced in another currency are left out of the estimate), with the lines in its description. Its owner is the client's **account manager** (the first holder of that account-team role), else the storefront's default owner. The owner and the storefront's team are notified (`sales.storefront_request`, switchable like other notifications).
- **Status follows the sales record**, not a separate state machine: _requested_ until a quote for the opportunity is sent, _quoted_ after, _accepted_ once a quote is accepted or the opportunity won, _closed_ if it's lost or deleted. The portal links the request to its quotes the viewer may see (sent, and addressed to them or they see the company's quotes).
- **Drafting a quote from a request** (`sales:write` at the client) copies its lines: products at their catalog price, generic lines at the estimate, the unlisted request as a zero-priced line to fill in, for the request's opportunity and requester.
- **Who may request and see.** Browsing is open to every portal account at a client with the module on. Requesting is the new `portal.storefront:request` permission (approvers and admins), and client users too when the storefront lets everyone. Requesters see their own requests; approvers and admins (who see the company's quotes) see the company's.
- **Automation:** `sales.storefront.requested` is raised with the lines, requester, opportunity and estimate, so workflows can trigger on it; `sales.opportunity.created` is raised as usual.

## Consequences

- No approval step before a client user's request reaches sales; an optional approval threshold (route large requests to the company's approver first) is a follow-up.
- No price books, so no client-specific prices; when they come, linked items should price from the client's book.
- Item images aren't sent to the malware scanner (staff upload them); if that matters, they can join the scan queue like receipts.
- Requests aren't editable after sending; changes happen on the quote.

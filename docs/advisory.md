# Advisory

The advisory module (`advisory`) covers the vCIO and vCISO side of managed services: knowing each client's goals and who to talk to, reviewing them against your standards, and seeing how well they line up (design doc §8.17). It needs the CRM module. Turn it on in **Settings → Modules**. Its pages are under **Advisory** on the rail, next to compliance.

## Service tiers

**Advisory → Standards → Service tiers** lists your tiers, such as *Essentials* and *Premium*. A client's tier decides which standards apply to it. Removing a tier leaves its clients without one, and standards limited to it apply to every client again. Keeping tiers needs `advisory:manage`.

## Client profiles

**Advisory → Advised clients** lists your clients with their tier, vCIO and vCISO, and their alignment score. It also shows how many standards are misaligned or due for review, and any open review. **Only clients I advise** narrows it to clients where you're the vCIO, vCISO or account manager.

A client's page holds its **profile**:
- the tier
- the vCIO, vCISO and account manager
- business goals and priorities, and notes
- **stakeholders**: the client's contacts, each in a role (decision maker, finance, technical contact, champion or other)

## The standards library

**Advisory → Standards** is your library of best practices (ADR-107). Each standard has:
- a **key** that doesn't change, such as `identity.mfa-everyone`
- a category
- the question, in business language
- why it matters, how to check it, and the usual remedy
- a priority (low to critical)
- a review interval
- optionally, the tiers it's limited to

The **MSP standards library** pack (Settings → Packs → built-in) adds 34 standards across identity, endpoints, email, backup, network, security operations, business continuity, lifecycle and governance. They're a starting point: edit them to make them yours. A standard you've edited is kept as it is when the pack is reinstalled or upgraded. **Retire** a standard to stop reviewing it. Keeping the library needs `advisory:manage`.

Packs can carry standards of their own as `standards/<key>.json` files (see [Packs](./packs.md)).

## Alignment

A client's page lists each standard that applies to it, by category (ADR-108). Each one is **aligned**, **misaligned**, **not applicable** (with a reason) or **not reviewed**. Recording one directly sets its next review a review interval from today.

### Alignment reviews

**Start a review** on a client's page to check the standards that are due, or every standard.
- Assign it to someone, with a due date. Reviews show under **Advisory → Alignment reviews**, where **Assigned to me** shows your own.
- Each answer starts from the client's current alignment and its last automatic check, marked **Prefilled**.
- **Complete it** to make its answers the client's alignment. Standards left not reviewed stay as they were. The score is kept on the review.
- `alignment_review.completed` lets a workflow act on it, for example to email the client a summary.

### Automatic checks

A standard can be checked by a workflow. The workflow is usually scheduled and runs for one client, such as a nightly check that every Microsoft 365 user has MFA. It ends with the **Record a standards check** step (`core.advisory.record_check`), giving:
- the standard's key
- whether the client is aligned
- a summary and the data behind it

The check sets the client's alignment, unless the standard is marked not applicable there. The workflow that records a check is remembered, so **Run checks** on the client's page, or **Run checks first** when starting a review, runs it again.

When a check or a review turns a standard misaligned, `standard.misaligned` is raised with the standard and its remedy. Workflows can turn it into a ticket or a recommendation.

### The score

The **alignment score** is the share of a client's answered standards that are aligned, weighted by priority: critical counts 4, high 3, medium 2 and low 1. Standards not reviewed, or not applicable, don't count. It's shown overall and per category, kept daily for the trend, and it's a factor in [client health](./health.md) (**Alignment with standards**, weight 2 by default, set in the organization's health model).

## Permissions

| Permission | Where | Lets you |
|---|---|---|
| `advisory:read` | Organization | See client profiles, alignment and reviews, and the standards library |
| `advisory:advise` | Organization | Keep profiles and stakeholders, record alignment, run checks and reviews |
| `advisory:manage` | Instance | Keep the standards library and service tiers |

Technicians and sales users have `advisory:read` and `advisory:advise`, and read-only users `advisory:read`.

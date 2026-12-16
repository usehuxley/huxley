# Advisory

The advisory module (`advisory`) covers the vCIO and vCISO side of managed services: knowing each client's goals and who to talk to, reviewing them against your standards, seeing how well they line up, planning what to change with them, and presenting it all in business reviews (design doc §8.17). It needs the CRM module. Turn it on in **Settings → Modules**. Its pages are under **Advisory** on the rail, next to compliance.

## Service tiers

**Advisory → Standards → Service tiers** lists your tiers, such as *Essentials* and *Premium*. A client's tier decides which standards apply to it. Removing a tier leaves its clients without one, and standards limited to it apply to every client again. Keeping tiers needs `advisory:manage`.

## The advisor dashboard

**Advisory → Advisor Dashboard** shows, for the clients you advise (or every client, with **Every client**):
- business reviews coming up, and those whose preparation is overdue
- clients past their review cadence
- clients with standards due and no alignment review in a year
- recommendations waiting two weeks or more on a client's decision
- action items past their date

## Client profiles

**Advisory → Advised Clients** lists your clients with their tier, vCIO and vCISO, and their alignment score. It also shows how many standards are misaligned or due for review, and any open review. **Only clients I advise** narrows it to clients where you're the vCIO, vCISO or account manager.

A client's **advisors** are its vCIOs, vCISOs and account managers: whoever holds a role named **vCIO**, **vCISO** or **Account Manager** (in any capitalisation) on the client's [account team](crm.md#account-teams), kept in the **Account Team** card on the client's Overview. The advisory page shows them, with a **Manage Account Team** link there. A role may have several people; they're listed first added first, and where advisory needs just one (the vCIO a new business review is assigned to and who's told about it), it takes the first.

A client's page holds its **profile**:
- the tier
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

**Start a Review** on a client's page to check the standards that are due, or every standard.
- Assign it to someone, with a due date. Reviews show under **Advisory → Alignment Reviews**, where **Assigned to Me** shows your own.
- Each answer starts from the client's current alignment and its last automatic check, marked **Prefilled**.
- **Complete It** to make its answers the client's alignment. Standards left not reviewed stay as they were. The score is kept on the review.
- `alignment_review.completed` lets a workflow act on it, for example to email the client a summary.

### Automatic checks

A standard can be checked by a workflow. The workflow is usually scheduled and runs for one client, such as a nightly check that every Microsoft 365 user has MFA. It ends with the **Record a standards check** step (`core.advisory.record_check`), giving:
- the standard's key
- whether the client is aligned
- a summary and the data behind it

The check sets the client's alignment, unless the standard is marked not applicable there. The workflow that records a check is remembered, so **Run Checks** on the client's page, or **Run checks first** when starting a review, runs it again.

When a check or a review turns a standard misaligned, `standard.misaligned` is raised with the standard and its remedy. Workflows can turn it into a ticket or a recommendation.

### The score

The **alignment score** is the share of a client's answered standards that are aligned, weighted by priority: critical counts 4, high 3, medium 2 and low 1. Standards not reviewed, or not applicable, don't count. It's shown overall and per category, kept daily for the trend, and it's a factor in [client health](./health.md) (**Alignment with standards**, weight 2 by default, set in the organization's health model).

## Plans: recommendations, initiatives and the roadmap

**Plan and Roadmap** on a client's advisory page holds what you recommend they change (ADR-109).

### Recommendations

A recommendation is a change for the client, written in business terms. It has:
- a priority
- a one-time cost and a monthly cost
- the effort it takes
- a target quarter

**Suggest From Misalignments and Risks** drafts one for each misaligned standard (using the standard's remedy) and each open risk being mitigated that doesn't have one yet. Running it again doesn't repeat them.

A recommendation starts as a **draft**, which only staff see. **Propose** it and the client sees it in the portal, under **Technology Plan** (approvers and admins). There they **approve** it, put it off (**Not Now**), or **decline** it, with a note. A decision made in a meeting is recorded on the plan page, naming who decided. A decision can be changed until the work on it starts.
- `recommendation.approved`, `recommendation.deferred` and `recommendation.declined` let workflows follow up.
- **Record It as a Risk** turns a declined recommendation into a risk in the register (the compliance module), treated as accepted. From the risk's page you can ask the client to accept it formally, with an expiry.
- A decided recommendation stays on the record. Drafts and proposals can be deleted.

### Initiatives and the roadmap

Group related recommendations into an **initiative**, such as *Server refresh 2027*, with the quarters it runs from and to. The **roadmap** shows initiatives across eight quarters, with recommendations outside an initiative under the quarter they're targeted at, and each quarter's one-time cost. Reschedule an initiative by changing its quarters. The client sees the same roadmap in the portal, without drafts.

### Turning approved work into work

An approved recommendation becomes:
- an **opportunity**, with its costs (the sales module)
- a **project** (the projects module)
- a **ticket** (the service desk)

An initiative with approved recommendations becomes an opportunity or a project, and is then in progress. The plan links to the work and shows its status. Mark a recommendation **done** when it's finished.

## Budgets and the lifecycle forecast

### Hardware lifecycle

**Advisory → Standards → Hardware lifecycle** sets, for each asset type, when it's due for replacement and what a replacement costs (ADR-110):
- after a number of years from purchase (workstations 5, servers 6, network devices 7, printers 6, mobile devices 3 to start)
- or when its warranty ends
- whichever comes first

A client's **Budget** page lists their assets coming due, from the asset list (purchase dates and warranties), with overdue ones flagged. **Draft Replacement Recommendations** adds one recommendation per asset type and quarter to the plan, costed and in that quarter. Running it again doesn't repeat them. Keeping the rules needs `advisory:manage`.

### The technology budget

**Budget** on a client's advisory page shows one to five years by quarter, by category, with a total for each year. It's built from:
- **active agreements:** their lines' monthly value, in each quarter the agreement runs (*Managed services*)
- **the plan:** each recommendation's one-time cost in its quarter (or its initiative's first quarter), and its monthly cost from then on, in its category. Recommendations without a quarter are left out and counted.
- **hardware coming due**, by asset type, until replacement recommendations are on the plan. Then it's counted there instead.
- **budget lines** added on the page, for costs that are in neither, such as a licence increase

What you see depends on what you may read: agreements need `agreement:read`, hardware coming due `asset:read`, invoiced totals `billing:read`, and committed quotes `sales:read`, at that client. Without them, those parts are left out rather than shown through advisory. The replacement forecast and drafting replacements need `asset:read` too.

Two **scenarios**: *recommended* has everything; *minimum* leaves out recommendations the client hasn't approved yet, and budget lines marked recommended only. Under the totals, **Invoiced** (approved and sent invoices, by issue date) and **Committed by accepted quotes** show the actuals. **Export CSV** downloads the budget, a row per line and a column per quarter.

## Business reviews (QBR, EBR and security reviews)

**Advisory → Business Reviews** lists the reviews being prepared and those delivered (ADR-111).

### Templates and cadence

Three templates ship, one per audience:
- **Quarterly business review** (QBR), with operational detail
- **Executive business review** (EBR), short and business-level
- **Security review**, for the vCISO

Each is a list of sections:
- **summary**: the executive summary and talking points
- **service**: tickets opened and resolved, SLA targets met, satisfaction, ticket types and recurring issues
- **health**: the client's health score and its reasons
- **alignment**: the alignment score, by category, and what's misaligned
- **security**: compliance posture by framework, open risks, those above appetite, and accepted ones
- **roadmap**: initiatives, what was done, and the next twelve months' budget
- **recommendations**: those waiting for the client's decision
- **actions**: action items, open and done
- **text**: your own text

A review is assembled with what the person assembling it may read: the service section needs `ticket:read`, health `crm:read`, security `grc:read`, and the roadmap's budget follows the budget's rules above. A section they can't read says it isn't included, in the app, the PDF and the portal. A review the cadence pack creates has only advisory's own data until someone assembles it again.

Templates can be added and changed through the API (`advisory:manage`).

**Advisory → Standards → Business review cadence** sets how often each service tier gets each kind of review. The **Business review cadence** pack runs every weekday morning (the **Find business reviews due** step, `core.advisory.reviews_due`). For each client that's due within the lead time (three weeks), with no review already being prepared, it:
- creates the next review, assigned to the client's vCIO (the first on its account team)
- assembles it from that period's advisory data (the vCIO assembles it again for the rest)
- raises `review.due` and tells the vCIO

It also tells owners about action items past their due date (`action_item.overdue`), once each.

### Preparing a review

Start one by hand with **Prepare a Review** on a client's advisory page. The review is **assembled from live data** for its period, and **Refresh the Data** assembles it again while it's being prepared. Alongside the sections:
- Write the **executive summary**, and **talking points** that only staff see.
- Set the meeting's time and place (`review.scheduled`), and add **attendees**: your staff and the client's contacts.
- **Propose Times** suggests five times in the next two weeks when every staff attendee (or the owner) is free: within their working hours (weekdays 09:00–17:00 UTC for anyone without a schedule), not on time off, and not busy in their synced calendar. Pick one, then save. Client contacts' calendars aren't read.
- **Draft the Summary with AI** writes an executive summary and talking points from the review's own data. It's written for the template's audience and cites each claim as [1], [2]…, with the numbered facts listed below it. Nothing is saved until you save. It needs an AI provider (Settings → AI).
- **Mark Ready** when it's prepared.

### In the meeting

- **Present** shows it full screen, one section at a time (arrow keys move between them).
- **PDF** downloads it.
- Record the client's **decisions** on the recommendations waiting for one. Each decision records the review it was made in.
- Add **action items** for you or for the client, with an owner and a date. Open action items show in every review until they're done.
- Keep **meeting notes**, which only staff see, and record who came.

### Delivering

**Deliver** assembles it one last time and freezes it: it stays as it was delivered. The client then sees it in the portal under **Business Reviews** (approvers and admins), with a PDF, unless it's set not to be shown. Summary and talking-point changes stop at delivery, but notes can still change. `review.delivered` carries the attendees, the summary and the action items, so a workflow can send the follow-up. Every past review stays on the client's page.

## Reports

The report builder (Dashboards) has sources for both modules:
- **Recommendations**
- **Alignment with standards**
- **Risks**
- **Compliance controls**
- **Compliance evidence**

Each is limited to the clients you can read, with `advisory:read` or `grc:read`.

## Permissions

| Permission | Where | Lets you |
|---|---|---|
| `advisory:read` | Organization | See client profiles, alignment and reviews, and the standards library |
| `advisory:advise` | Organization | Keep profiles and stakeholders, record alignment, run checks and reviews, and keep plans and record decisions |
| `advisory:manage` | Instance | Keep the standards library, service tiers, lifecycle rules, review templates and cadences |

Technicians and sales users have `advisory:read` and `advisory:advise`, and read-only users `advisory:read`. Turning recommendations into work also needs that module's permission at the client: `sales:write`, `project:manage` or `ticket:write`, and `risk:manage` to record a risk.

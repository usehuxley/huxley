# Advisory

Advisory is the vCIO and vCISO side of managed services: knowing each client's goals and who to talk to, checking them against your standards, planning what to change with them, budgeting for it, and presenting it all in business reviews.

**Who this is for:** vCIOs, vCISOs and account managers who advise clients, and the administrators who keep the standards library.

**Before you start:**

- The **Advisory (vCIO and vCISO)** module must be on (**Settings → Modules**). It needs the **Clients and contacts** module.
- To see advisory pages you need **view client profiles and plans** (`advisory:read`). To record alignment, run reviews and keep plans you need **advise** (`advisory:advise`). Technicians and sales users have both.
- To keep the standards library, service tiers and lifecycle rules you need **manage advisory** (`advisory:manage`).
- A client's advisors come from its **account team**: put people in roles named **vCIO**, **vCISO** or **Account Manager** first (see [Account teams](crm.md#account-teams)).

The pages are in the **Advisory** space on the rail, under the **Advisory** group: **Advisor Dashboard**, **Advised Clients**, **Business Reviews**, **Alignment Reviews** and **Standards**. Clicking **Advisory** on the rail opens the **Advisor Dashboard**.

## Words used on this page

- **Standard**: one of your best practices, such as "Every user signs in with MFA", phrased as a question.
- **Alignment**: whether a client meets a standard: **Aligned**, **Misaligned**, **Not applicable** or **Not reviewed**.
- **Recommendation**: a change you propose to a client, in business terms, with its cost.
- **Initiative**: a group of related recommendations, such as "Server refresh 2027", on the roadmap.
- **Business review**: a meeting with the client (QBR, EBR or security review) and the report you present in it.

## See what needs you today

**Advisory → Advisor Dashboard** shows, for the clients you advise:

- **Business Reviews Coming Up**
- **Preparation Overdue**: reviews past their due date, or meeting within two days, still being prepared
- **Past Their Review Cadence**: clients whose tier says a review is overdue, with none being prepared
- **Alignment Reviews Overdue**
- **Waiting on Clients**: recommendations waiting two weeks or more for the client's decision
- **Action Items Overdue**

Tick **Every client** and click **Show** to see every client you can see instead.

<Screenshot alt="Advisory → Advisor Dashboard showing the lists Business reviews coming up, Preparation overdue, Past their review cadence, Alignment reviews overdue, Waiting on clients and Action items overdue, with the Every client box and Show button at the top" />

## Keep a client's profile {#client-profiles}

**Advisory → Advised Clients** lists your clients with their service tier, advisors and alignment score, how many standards are misaligned or due, and **Review open** if a review is in progress. Search by name, or set **Advisor** to **Me** to see only the clients where you're the vCIO, vCISO or account manager.

Click a client to open its advisory page. To keep its profile:

1. In **Profile**, set the **Service tier**, **Business goals**, **Priorities** and **Notes**, and click **Save**.
2. In **Stakeholders**, pick a **Contact** and their **Role** (**Decision maker**, **Finance**, **Technical contact**, **Champion** or **Other**) and click **Add**.

**Advisors** shows the client's vCIOs, vCISOs and account managers. Click **Manage Account Team** to change them. Where advisory needs just one person (for example, who a new business review is assigned to), it takes the first one added.

## Check a client against your standards

The **Alignment** card on a client's advisory page lists each standard that applies to the client, by category, with the client's score per category.

### Record one standard

1. Find the standard in **Alignment**. It shows the question, how to check it and the usual remedy.
2. Choose **Aligned**, **Misaligned**, **Not applicable** or **Not reviewed**, add **Notes** (a reason, for not applicable), and click **Record**.

Recording sets the standard's next review one review interval from today.

### Run an alignment review

An alignment review goes through many standards at once and is assigned to someone.

1. On the client's advisory page, under **Alignment Reviews**, give it a **Title** (for example "Q2 alignment review"), choose who it's **Assigned to** and when it's **Due**.
2. Tick **Every standard, not only those due** if you want all of them. Leave **Run checks first** ticked to run automatic checks before you start.
3. Click **Start a Review**.
4. Work through the standards. Each answer starts from the client's current alignment and its last automatic check, marked **Prefilled**. Click **Save** as you go.
5. Click **Complete It**. Its answers become the client's alignment; standards left **Not reviewed** stay as they were. The score is kept on the review.

**Advisory → Alignment Reviews** lists all reviews. Set **Assignee** to **Me** for your own, and **Status** to **Including Finished** for completed ones. To abandon one, open it and click **Cancel the Review**.

### Automatic checks

Some standards are checked by a workflow, for example a nightly check that every Microsoft 365 user has MFA. Click **Run Checks** at the top of a client's advisory page to run them now. Checks don't change a standard marked not applicable.

### The alignment score

The score is the share of a client's answered standards that are aligned, weighted by priority: **Critical** counts 4, **High** 3, **Medium** 2 and **Low** 1. Standards not reviewed or not applicable don't count. It's shown overall and per category, kept daily for the trend, and feeds [client health](health.md) as **Alignment with standards**.

## Plan changes with a client {#plans-recommendations-initiatives-and-the-roadmap}

Click **Plan and Roadmap** on a client's advisory page.

### Add a recommendation

1. Click **Recommendation**.
2. Fill in the **Title** (for example "Replace the 2017 file server"), **Why, in business terms**, **Priority**, **One-time cost**, **Monthly cost**, **Effort** and **Target quarter**, and optionally an **Initiative**.
3. Tick **Propose it to the client now** if they should see it straight away; otherwise it stays a **Draft**, which only staff see.
4. Click **Add It**.

**Suggest From Misalignments and Risks** drafts one recommendation for each misaligned standard (using its remedy) and each open risk being mitigated that doesn't have one yet. Running it again doesn't repeat them.

To change a recommendation, open it, edit it and click **Save**. Tick **Proposed to the client (they see it in the portal)** to propose a draft. Drafts and proposals can be removed with **Delete It**.

### Record the client's decision

Clients decide on proposed recommendations in the client portal, under **Technology Plan** (approve, **Not Now**, or decline). If they decide in a meeting instead:

1. Open the recommendation on the plan.
2. Under **The client's decision**, choose **Approve**, **Defer** or **Decline**, type **Who decided**, and add a **Note**.
3. Click **Record the Decision**.

You can change a decision until work on it starts. A declined recommendation can be turned into an accepted risk with **Record It as a Risk** (needs the compliance module and `risk:manage`). From the risk you can then ask the client to accept it formally.

### Group recommendations into initiatives

1. Click **Initiative**, give it a **Title** (for example "Server refresh 2027") and the quarters it **Starts** and **Ends**, and click **Add It**.
2. Put recommendations into it by choosing it as their **Initiative**.

The **Roadmap** shows initiatives across eight quarters, with recommendations outside an initiative under their target quarter, and each quarter's one-time cost. To reschedule an initiative, open it and use **Change or reschedule it**. The client sees the same roadmap in the portal, without drafts.

### Turn approved work into real work

When a recommendation is approved, its buttons turn it into:

- an opportunity with its costs (needs the Sales module and `sales:write`)
- a project (needs the Projects module and `project:manage`)
- a ticket (needs the service desk and `ticket:write`)

An initiative with approved recommendations can become an opportunity or a project with **Make an Opportunity** or **Make a Project**. The plan links to the work and shows its status. Click **Mark Done** when the recommendation is finished. Declined and done ones move to **Declined and Done**.

<Screenshot alt="A client's Plan and Roadmap page: the Roadmap across eight quarters with two initiatives, and below it the Recommendations list with one approved recommendation open showing the Make an opportunity, Make a project, Make a ticket and Mark Done buttons" />

## Build a technology budget

Click **Budget** on a client's advisory page.

1. Choose the **Scenario** and how many **Years** (1 to 5), and click **Show**.
   - **Recommended** includes everything.
   - **Minimum** leaves out recommendations the client hasn't approved yet, and budget lines marked recommended only.
2. Read the budget by quarter and category, with **Totals by year**. Under the totals, **Invoiced** and **Committed by accepted quotes** show what's actually been spent.
3. To add a cost that isn't anywhere else, such as a licence increase, go to **Budget Lines**, fill in **Item**, **Category**, **Quarter**, **One-time cost** and **Monthly cost**, tick **Recommended scenario only** if it applies, and click **Add**.
4. Click **Export CSV** to download it, a row per line and a column per quarter.

The budget is built from:

- **Active agreements**: their lines' monthly value in each quarter the agreement runs.
- **The plan**: each recommendation's one-time cost in its quarter (or its initiative's first quarter), and its monthly cost from then on. Recommendations without a quarter are left out.
- **Hardware Coming Due**: assets due for replacement, by asset type, until replacement recommendations are on the plan.
- **Budget Lines** you added.

**Hardware Coming Due** lists the client's assets due for replacement, with overdue ones flagged. Click **Draft Replacement Recommendations** to add one recommendation per asset type and quarter to the plan, costed. Running it again doesn't repeat them.

You only see the parts you're allowed to read at that client: agreements need `agreement:read`, hardware `asset:read`, invoiced totals `billing:read` and accepted quotes `sales:read`. Missing parts are left out.

## Run a business review {#business-reviews-qbr-ebr-and-security-reviews}

A business review is assembled from live data for its period and frozen when you deliver it. Three templates ship:

- **Quarterly business review** (QBR), with operational detail
- **Executive business review** (EBR), short and business-level
- **Security review**, for the vCISO

**Advisory → Business Reviews** lists reviews being prepared. Set **Owner** to **Me** for yours, and **Status** to **Including Delivered** for past ones.

### Prepare it

1. On the client's advisory page, under **Business Reviews**, choose a **Template** and click **Prepare a Review**. (The business review cadence pack can also create them for you; see below.)
2. In **Meeting and Summary**, set the **Title**, **From** and **To** times, **Where (room or link)**, the **Executive summary**, and **Talking points (staff only)**. Click **Save**.
3. Under **Attendees**, add your staff and the client's contacts in **Who**.
4. Under **Help Preparing**:
   - **Propose Times** suggests five times in the next two weeks when every staff attendee is free, for the **Meeting length (minutes)** you set. It checks their working hours, time off and synced calendars, not the client's.
   - **Draft the Summary with AI** writes an executive summary and talking points from the review's data, citing each claim as [1], [2]… with the facts listed under **Cited facts**. Nothing is saved until you click **Save**. It needs an AI provider (**Settings → AI**).
5. **Refresh the Data** assembles the sections again while you prepare.
6. Click **Mark Ready** when it's prepared (**Back to Preparing** undoes it).

The review's sections depend on the template: the executive summary, service (tickets, SLAs, satisfaction, recurring issues), client health, alignment, security (compliance posture and risks), the roadmap and budget, recommendations waiting for a decision, action items, and your own text. Sections you can't read (for example service without `ticket:read`, or security without `grc:read`) say they aren't included.

### Present it

1. Click **Present** to show it full screen, one section at a time. Use **Next** and **Back**, or the arrow keys.
2. Click **PDF** to download it.
3. Under **Decisions**, record the client's decision on each recommendation waiting for one (**Approve**, **Defer** or **Decline**, and **Who decided**). Each decision records the review it was made in.
4. Under **Action Items**, add an **Action**, **Who** owns it (your staff or the client's), and **By** when, and click **Add**. Open action items show in every review until they're marked **Done**.
5. Mark each attendee as **Came** or **Didn't come**, and keep **Meeting notes (staff only)**.

<Video title="Presenting a business review" summary="60–90s: open a ready QBR, click Present and step through the sections with the arrow keys, exit, record an Approve decision and add an action item, then click Deliver" />

### Deliver it

Click **Deliver**. It's assembled one last time and frozen as it was delivered. If **Show it to the client in the portal once delivered** is ticked, the client's approvers and admins see it in the portal under **Business Reviews**, with the PDF. After delivery the summary and talking points can't change, but notes can. Every past review stays on the client's advisory page.

## For administrators

All of these are on **Advisory → Standards** and need `advisory:manage`.

### The standards library

Each standard has a **Key** that never changes (for example `identity.mfa-everyone`), a **Category**, the **Question** in business language, **Why it matters**, **How to check**, the **Usual remedy**, a **Priority**, how often to **Review every (days)**, and optionally **Only for these tiers** (with no tiers it applies to every client).

- Click **Add a Standard** to add one, fill it in and click **Add It**.
- Click a standard to edit it. Tick **Retired (no longer reviewed)** to stop reviewing it.

The built-in **MSP standards library** pack (**Settings → Packs**) adds 34 standards across identity, endpoints, email, backup, network, security operations, business continuity, lifecycle and governance. Edit them to make them yours; a standard you've edited is marked **Edited** and kept as it is when the pack is reinstalled or upgraded. Packs can carry standards as `standards/<key>.json` files (see [Packs](packs.md)).

### Service tiers

Under **Service Tiers**, type a **Tier name** (for example "Premium") and click **Add**. A client's tier decides which standards apply to it and how often it gets business reviews. Removing a tier leaves its clients without one, and standards limited to it apply to every client again.

### Hardware lifecycle

Under **Hardware Lifecycle**, set for each asset type **Replace after (years)** and the **Replacement cost**. An asset is due after that many years from purchase, or when its warranty ends, whichever comes first. The starting values are workstations 5, servers 6, network devices 7, printers 6 and mobile devices 3.

### Business review cadence

Under **Business Review Cadence**, set how often each service tier gets each kind of review (or **Never**). Install the built-in **Business Review Cadence** pack. Every weekday morning it finds clients due within three weeks with no review being prepared, creates the next review assigned to the client's vCIO, assembles it, and tells the vCIO. It also tells owners about overdue action items, once each.

### Automatic standards checks

A check is a workflow, usually scheduled and run for one client, that ends with the **Record a standards check** step (`core.advisory.record_check`), giving the standard's key, whether the client is aligned, and a summary with the data behind it. Huxley remembers which workflow recorded a check, so **Run Checks** and **Run checks first** run it again. See [Workflows](workflows.md).

### Reports

The report builder has data sources for advisory and compliance: **Recommendations**, **Alignment with standards**, **Risks**, **Compliance controls** and **Compliance evidence**. Each is limited to the clients you can read. See [Reports](reports.md).

## Permissions

| Permission | Where | Lets you |
|---|---|---|
| `advisory:read` | Organization | See client profiles, alignment, plans and reviews, and the standards library |
| `advisory:advise` | Organization | Keep profiles and stakeholders, record alignment, run checks and reviews, keep plans and budgets, record decisions |
| `advisory:manage` | Instance | Keep the standards library, service tiers, hardware lifecycle rules, review templates and cadences |

Technicians and sales users have `advisory:read` and `advisory:advise`; read-only users have `advisory:read`. Turning recommendations into work also needs that module's permission at the client: `sales:write`, `project:manage` or `ticket:write`, and `risk:manage` to record a risk.

## Technical details

### Events

Workflows can follow up on these:

| Event | When |
|---|---|
| `alignment_review.completed` | An alignment review is completed |
| `standard.misaligned` | A check or review turns a standard misaligned (with the standard and its remedy) |
| `recommendation.approved`, `recommendation.deferred`, `recommendation.declined` | The client decides |
| `review.due` | The cadence pack creates a review |
| `review.scheduled` | A review's meeting time is set |
| `review.delivered` | A review is delivered (with attendees, summary and action items) |
| `action_item.overdue` | An action item passes its date |

Steps: `core.advisory.record_check` (record a standards check), `core.advisory.reviews_due` (find business reviews due), `core.advisory.review.update` (change a review, for example its owner when the primary vCIO isn't the right one) and `core.advisory.recommendation.convert` (turn an approved recommendation into a ticket, project or opportunity).

### API

Everything above is available under `/api/v1/advisory/…`, including review templates, which can only be added or changed through the API (`advisory:manage`). See the [API reference](https://docs.usehuxley.io/api/reference/).

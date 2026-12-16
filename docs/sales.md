# Sales

Turn on **Sales and quoting** (Settings → Modules). It needs CRM and Contracts. **Pipeline** and **Leads** then appear in the **Sales** space for anyone with `sales:read`. The built-in **Sales** role works leads and opportunities; read-only users can look (ADR-063).

**Costs and margins** need `cost:read`, which the Sales role has. Without it, quotes, sales orders and estimates come without line costs, the first year's cost or the margin, a review's margin reason says only that the margin is under the floor, and saving a quote keeps each line's cost as it is (a new line takes its catalog cost).

## Leads

**Sales → Leads** holds people who may buy, before there's a deal: the company, a person, how to reach them, where they came from, and notes. Forms, workflows and the API can capture them too (`POST /api/v1/leads`).

- **Convert** makes the client (a new client organization with relationship *prospect*, or an existing client you pick), a contact from the lead's person, and an opportunity, and takes you to the opportunity.
- **Disqualify** marks a lead not worth pursuing, with a reason. Setting its status back to *Working* picks it up again.

## The pipeline

**Sales → Pipeline** shows open opportunities by stage. Drag a card to another stage to move it, or onto **Won** or **Lost** to close it with a reason. The header adds up one-time and monthly value and the weighted pipeline. **List** shows any status, filterable and searchable by name, client or number (`OPP-12`).

An opportunity's page has its details, the stage strip (click a stage to move it), **Won** and **Lost**, its value (one-time, monthly, first year, weighted) and its stage history.

- **Probability** comes from the stage unless you set one.
- **Weighted value** is (one-time + 12 × monthly) × probability.
- **Forecast** puts it in pipeline, best case or commit (or leaves it out).

## Scoping

An opportunity's **Open Scoping** opens a workspace where the work is scoped before it's quoted (ADR-072).

1. **Start** with the kind of engagement: a project, a managed services onboarding, a migration or an assessment. Each has its own sections, for example objectives, in scope, out of scope, deliverables, assumptions, client responsibilities, acceptance criteria, timeline and change control.
2. **Discovery:** add meeting notes, call transcripts, and documents' text, such as an RFP or a site survey.
3. **Draft with AI** writes each section nobody has edited, using your AI provider through the **Presales scoping** pack (install it from **Packs** and switch on its workflow's trigger). It reads:
   - the discovery;
   - the client's people, sites and devices in Huxley, and its agreements;
   - approved scopes of past won work of the same kind, for structure only.

   It cites what it drew on, and it never invents facts: what it can't find out becomes an **open question** to ask the client. Sections you've written are left alone, and answered questions inform the next draft.
4. **Edit** any section. It's yours from then on.
5. **Approve** keeps the scope as a numbered version. A quote on the opportunity can **carry** an approved version (on the quote page). The client then sees it in the portal, signs it with the quote (it's part of what's agreed to), and it appears in the quote's PDF.

### Estimate and quote

Below the Scope of Work, the **Estimate** turns it into effort and things to buy (ADR-073):

- **Work breakdown:** phases and tasks. Each task has a **role**: a catalog service priced per hour, such as *Engineer* at its hourly price. It also has **low, likely and high** hours, and the Scope of Work deliverable it serves. A task's expected hours are (low + 4 × likely + high) ÷ 6.
- **Bill of materials:** catalog products with quantities, and how each quantity was arrived at (for example "one per user, 30 users"). An **alternate** becomes an option on the quote.
- **Risk** (low, medium or high) adds 10, 20 or 35% contingency to the hours.
- **Estimate with AI** drafts both with the Presales scoping pack. The work breakdown comes from the Scope of Work, grounded in your project templates and the hours actually logged on past projects' tasks. The materials are sized from the client's environment and matched to your catalog. Rows you edited are kept.
- **Build the Quote** makes a draft quote on the opportunity. It has labour lines per role (the hours with contingency, rounded up to the half hour, at the role's price), then the materials, and it carries the latest approved Scope of Work.

Once the deal is won and its order starts the project, **Estimate against actual** on the scoping page compares each task's estimated hours with the hours logged on it. Past projects' actual hours also inform the next estimate.

Before building, the estimate lists what to settle:

- an unapproved scope, or open questions;
- tasks without a priced role, or roles without an hourly price;
- materials not matched to the catalog;
- deliverables no task serves.

## Quotes

**Sales → Quotes**, or **New Quote** on an opportunity, starts one. The quote page is the builder:

- **Add from the catalog** fills in the SKU, name, unit, cost and price; or add a **line** of your own, or a **section** heading. Lines can be one-time or recurring (monthly, quarterly, annual), with a quantity, unit price, discount and unit cost. Tick **Option** for something the client may take or leave; options count once the client takes them.
- **Totals** update as you type: one-time, monthly, the first year (one-time + 12 months) and the **margin** on it. Options count once the client takes them.
- **Save** keeps the quote. **Mark Sent** records that it went out and keeps what was sent as a **revision**. Changing a sent quote starts the next revision; send it again when it's ready.
- **Accepted** or **Declined** records the client's answer: who, and the options taken or why not. Accepting wins its opportunity.
- **PDF** downloads the quote with its sections, options and totals.

### Clients answer in the portal

A sent quote shows in the client portal under **Quotes** for its contact, and for the company's approvers and admins (ADR-065). They see it as sent, without costs, tick the options they want, type their name, **sign** on the pad and accept, or decline and say why. The quote's page then shows the signature, who signed, when, from where, and a fingerprint (SHA-256) of the revision they agreed to. Accepting wins the opportunity. A quote past its *valid until* date can't be accepted.

### Internal review

Review rules (below) decide which quotes need a second look before they go out: every quote, a margin below a percent, a first year above an amount, a line discounted more than a percent, a client's first quote, a product category, or an expression over the quote. A quote that matches one shows **Needs review** and why, and **Mark Sent** gives way to **Submit for Review** (ADR-066).

- **Submit for Review** sends it to the rule's reviewers through the **Quote review** pack (install it from **Packs**, then switch on its workflow's trigger). Reviewers approve, **request changes** or reject on the quote page or under **Approvals**, with a comment; the quote's owner is told.
- **Changed since the last review** lists the lines added, removed and changed, and the totals, so reviewers see only what's new.
- Once approved, it can be sent. Changing it afterwards needs a new review.
- **Send Without Approval** (administrators, `sales:review:override`) sends it anyway; the quote and the audit log record that.
- **Comments** go on the whole quote or a line. **Mention someone** to tell them; reply in the thread, and **Resolve** it when settled. Commenting needs `sales:write`, or being a reviewer of the quote's open review; reading the quote isn't enough. Lines with open comments say so in the builder.

## Activities

Leads and opportunities have an **Activity** card (ADR-070). **Log or Plan Something** adds:

- a **task**, with when it's due and who it's for (you, by default). Someone given a task is told.
- a **call**, with how long it took and how it went.
- a **meeting**, with when it is; tick *It's happened* once it has.
- a **note**.

Open tasks sit at the top until they're marked **Done**. **Sales → Activities** lists your tasks and meetings: overdue, today and coming up, plus what you finished lately.

### Logging email

Set a mailbox's **What it's for** to *Sales email* (**Settings → Mailboxes**), install the **Sales email logging** pack, and switch on its workflow's trigger. Then:

- **BCC the mailbox's address** on mail to clients and prospects, or point an IMAP or Microsoft 365 mailbox at it to sync.
- Each message is filed as an email activity on every contact it's from or to, on the contact's client's most recently changed open opportunity, and on open leads with those addresses.
- Addresses that match no one are left out, and a message is logged once.
- A sales mailbox never opens tickets.

## Forecast

**Sales → Forecast** shows a month, quarter or year. For each salesperson it shows, in first-year values (one-time plus twelve months of recurring):

- **Quota:** what they're expected to win.
- **Won:** deals won with their close in the period, and the percentage of quota.
- **Commit**, **best case** and **pipeline:** open deals expected to close in the period, by forecast category. Best case includes commit, and pipeline includes both. Deals left out of the forecast don't count.
- **Weighted:** the open deals' value times their probability.

Sales configurers (`sales:configure`) **set quotas** for a month or a quarter, from the forecast. Set them one way, monthly or quarterly, not both. A year shows the total of the quotas starting in it. The **Sales** dashboard (**Dashboards**) charts the pipeline and wins, and the `opportunities`, `quotes` and `sales_activities` sources are there for your own dashboards (see [Reporting data](analytics.md)) (ADR-071).

## Orders

Accepting a quote, whether in Huxley or by the client signing in the portal, makes a **sales order** (SO-*n*) at the client, with the lines agreed to: the options taken, not the rest. **Sales → Orders** lists them; the quote links to its order (ADR-069).

The order page shows each line's state: short, on order, ready, delivered, or waiting for the agreement. From there:

- **Set aside stock** allocates what's in stock for the one-time product lines. It draws from the nearest organization above the client that stocks the product, and from the locations with the most first. This takes `inventory:write`.
- **Order what's short** drafts purchase orders, one per vendor, for what's still missing. The lines are bought for the order and set aside for it when they arrive. Products whose catalog vendor matches no vendor are listed so you can order them by hand. This takes `procurement:write`; see [Purchasing](purchasing.md).
- **Deliver what's ready** uses what's set aside: it leaves stock and counts as delivered. Services and unstocked lines are delivered with the order.
- **Make the Agreement** hands the recurring lines to a new agreement for the client, as its billing lines. The agreement starts as a draft, unless you make it active. This takes `agreement:manage`.
- **Start a Project** creates the client's project. With a project template picked, it's laid out from the template. Without one, it's laid out from the opportunity's scoped work breakdown: its phases, its tasks with their expected hours (with contingency), and its milestones. This takes `project:manage`.

When every line is delivered, the order is **fulfilled**, and `sales_order.fulfilled` is raised for billing. **Close** it then. **Cancel Order** works on an open order nothing has been delivered from. It gives back the stock set aside for it; purchase orders made for it stay as they are.

## Settings

**Settings → Sales Pipeline** (`sales:configure`) keeps the stages (order, kind and chance of winning), the reasons deals are won and lost, and the **quote review** rules with who reviews each (`role:<key>`, `team:<id>` or `user:<id>`). A stage with open opportunities can't be removed until they move.

The same page keeps the **Lead and Opportunity Sources** list: the choices offered for a lead's or an opportunity's source. Renaming one renames it on the leads and opportunities that use it; removing one leaves their value alone (it shows as *not on the list*). The API is `/api/v1/picklists/sales-sources`.

## Events

`sales.lead.created`, `sales.lead.converted`, `sales.opportunity.created`, `sales.opportunity.updated`, `sales.opportunity.stage_changed`, `sales.opportunity.won`, `sales.opportunity.lost`, `sales.quote.created`, `sales.quote.sent`, `sales.quote.accepted`, `sales.quote.declined`, `quote.submitted_for_review`, `quote.approved`, `quote.changes_requested`, `quote.rejected`, `sales.activity.created`, `sales_order.created`, `sales_order.fulfilled`, `sales_order.closed` and `sales_order.cancelled`, for workflows: tell the account manager when a deal is won, start onboarding, post to a channel.

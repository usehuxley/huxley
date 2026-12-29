# Sales and quoting

The **Sales** space is where you follow a deal from first contact to signed order: capture leads, move opportunities through your pipeline, scope and estimate the work, build quotes the client signs in the portal, and hand the order to delivery, stock, billing and projects.

**Who this is for:** salespeople and account managers, sales managers who review quotes and set quotas, and administrators who set up the pipeline.

**Before you start**

- The **Sales and quoting** module must be on. It needs **Clients and contacts** and **Contracts** (the product catalog).
- To see leads, opportunities, quotes and orders you need **view sales** (`sales:read`). To capture and change them you need **work sales** (`sales:write`). The built-in **Sales** role has both.
- To see costs and margins you need **see costs** (`cost:read`). The Sales role has it. Without it, quotes and orders show prices but no unit costs or margin.
- Your products and services should be in the [Product catalog](catalog.md), so quotes can be built from them.

## How a deal moves through Huxley

1. A **lead** is someone who may buy, before there's a real deal.
2. Converting a lead makes a client, a contact and an **opportunity**: a deal you're working, with a value and a stage.
3. You can **scope** the opportunity (what's in and out) and **estimate** it (hours and materials).
4. A **quote** offers the work at a price. The client accepts and signs it in the portal, or you record their answer.
5. An accepted quote becomes a **sales order**, which you deliver: stock, purchasing, a recurring agreement and a project.

<Video title="From lead to signed quote" summary="2–3 min: add a lead, convert it, move the opportunity along the pipeline, build a quote from the catalog, mark it sent, then show the client signing it in the portal and the sales order that appears" />

## Work your leads

**Sales → Leads** lists people and companies who may buy. Leads also arrive from forms, workflows and the API.

**Add a lead**

1. Go to **Sales → Leads** and click **New Lead**.
2. Fill in the **Company**, the person's **First name**, **Last name**, **Email** and **Phone**, and where they came from (**Source**). With the [Marketing](marketing.md) module on, also pick the **Campaign** it came from; converting the lead keeps it on the opportunity.
3. Click **Add Lead**.

Use **Search leads** (company, person or email) and the **Status** filter (**New**, **Working**, **Disqualified**, **Converted**) to find them.

**Convert a lead into a deal**

1. Open the lead and click **Convert**.
2. Under **Client**, choose an existing client, or leave it on **New:** and the company name to make a new client (with the relationship _prospect_).
3. Click **Convert**. Huxley creates the client if needed, a contact from the lead's person, and an opportunity, and opens the opportunity.

**Disqualify a lead**

Click **Disqualify**, say **Why** (for example "No budget"), and click **Disqualify**. To pick it up again later, set its **Status** back to **Working** and click **Save**.

## Manage the pipeline

**Sales → Pipeline** shows your open opportunities as a board, one column per stage. The header adds up the one-time value, the monthly recurring value and the weighted pipeline.

- **Move a deal:** drag its card to another column.
- **Close a deal:** drag it onto **Won** or **Lost**, pick a **Reason** and add a **Note**, then click **Save**. Reasons feed win and loss reporting.
- **See a list:** click **List** to see opportunities of any status, with **Status** and search (name, client or number, such as `OPP-12`). Tick **Only mine** to see just your deals.

<Screenshot alt="Sales → Pipeline board view: stage columns with opportunity cards, the totals line in the header, and the Board / List switch and New Opportunity button at the top" />

**Create an opportunity**

1. Click **New Opportunity** on **Sales → Pipeline**.
2. Choose the **Client** and the **Stage**, then give it a **Name**, the **One-time value**, the **Monthly recurring** value and the **Expected close** date. Optionally set the **Owner**, **Contact**, **Source**, **Campaign** (with [Marketing](marketing.md) on) and **Description**.
3. Click **Create Opportunity**.

**The opportunity page**

- The stage strip across the top: click a stage to move the deal there. **Won** and **Lost** close it with a reason.
- **Details**: change the fields and click **Save**.
- **Value**: one-time, monthly, first year (one-time plus 12 months) and weighted.
- **Scope of Work**: **Open Scoping** (see below).
- **Quotes**: the deal's quotes, and **New Quote**.
- **History**: every stage change, by whom and when.
- **Activity**: calls, meetings, tasks and notes (see [Log calls, meetings and tasks](#log-calls-meetings-and-tasks)).

Three numbers on a deal:

- **Probability %** comes from the stage, unless you type your own.
- **Weighted value** is (one-time + 12 × monthly) × probability.
- **Forecast** puts the deal in **Pipeline**, **Best case** or **Commit**, or **Omitted** to leave it out of the forecast.

## Scope a deal before quoting {#scoping}

Scoping writes down what the work is, before you price it. On an opportunity, click **Open Scoping**.

1. **Start scoping:** pick the **Kind of engagement** (for example a project, a managed services onboarding, a migration or an assessment) and click **Start**. Each kind has its own sections, such as objectives, in scope, out of scope, deliverables, assumptions, client responsibilities, acceptance criteria, timeline and change control.
2. **Discovery:** add what you've learned. Pick a **Kind** (**Note**, **Transcript** or **Document**), give it a **Title**, paste the text, and click **Add to Discovery**. Meeting notes, call transcripts and the text of an RFP or site survey all belong here.
3. **Draft with AI** (optional) writes every section nobody has edited yet. It uses:
   - the discovery;
   - the client's people, sites, devices and agreements in Huxley;
   - approved scopes of past won work of the same kind, for structure only.

   It cites what it drew on and never invents facts. Anything it can't find out becomes an **open question**.

4. **Open questions:** type the client's **Answer** to each, or add your own under **Ask the client…**. Answers inform the next draft.
5. **Edit** any section and click **Save**. A section you've edited is yours: the AI leaves it alone from then on.
6. Click **Approve** to keep the scope as a numbered version under **Approved Versions**.

A quote can carry an approved version: the client then sees the scope in the portal, signs it along with the quote, and it's printed in the quote's PDF.

<Screenshot alt="The Scope of work page for an opportunity: the Discovery card with two sources, a drafted In scope section, the Open questions card, and the Draft with AI and Approve buttons at the top" />

### Estimate the work and build the quote

Below the scope, the **Estimate** card turns it into effort and things to buy.

- **Work breakdown:** phases and tasks. Each task has a **Role** (a catalog service priced per hour, such as _Engineer_), **Low**, **Likely** and **High** hours, and the **Deliverable** it serves. Expected hours are (low + 4 × likely + high) ÷ 6. Click **Save the Work Breakdown**.
- **Bill of materials:** catalog **Products** with a **Quantity** and the **Basis** for it (for example "one per user, 30 users"). Tick **An alternate** to offer it as an option on the quote. Click **Save the Materials**.
- **Risk** (low, medium or high) adds 10, 20 or 35% contingency to the hours.
- **Estimate with AI** drafts both. The work comes from the scope, your project templates and the hours actually logged on past projects. Materials are sized from the client's environment and matched to your catalog. Rows you've edited are kept.

Before you build the quote, the estimate lists what to settle: an unapproved scope or open questions, tasks without a priced role, materials not matched to the catalog, and deliverables no task serves.

Click **Build the Quote** to create a draft quote on the opportunity. It has a labour line per role (hours with contingency, rounded up to the half hour, at the role's hourly price), then the materials, and it carries the latest approved scope.

Once the deal is won and its project is running, **Estimate Against Actual** on the scoping page compares each task's estimated hours with the hours logged on it.

## Build a quote

Start a quote either from an opportunity (**New Quote** on its **Quotes** card) or from **Sales → Quotes → New Quote**: choose the **Client**, give it a **Title** and click **Start the Quote**.

The quote page is the builder:

1. At the top, set the **Title**, **Valid until** date, and the contact it's **For**.
2. Add lines:
   - **Add from the catalog…** fills in the name, unit, cost and price from the [catalog](catalog.md).
   - **Line** adds a line of your own; **Section** adds a heading.
   - For each line set the **Billing** (one-time, monthly, quarterly or annual), **Qty**, **Unit price**, **Disc %** and **Unit cost**. Use the arrows to reorder lines.
   - Tick **Option** for something the client may take or leave. Options count in the totals only once the client takes them.
3. Under **Wording**, write an **Introduction** and **Terms** for the client.
4. Under **Scope of Work**, choose which approved scope version the quote **Carries**, if any.
5. Click **Save**. **Totals** show one-time, monthly, first year and **Margin** as you type.

<Screenshot alt="A draft quote in the builder: a section heading, three catalog lines and one optional line ticked as Option, the Totals card with One-time, Monthly, First year and Margin, and the Save, PDF and Mark Sent buttons" />

**Send it**

1. Click **Mark Sent** once you've sent it (save first). Huxley keeps what was sent as a **revision**.
2. **PDF** downloads the quote with its sections, options, totals and carried scope.

Changing a sent quote and saving it starts the next revision. Send it again when it's ready. **Revisions** lists every version that went out. A draft that was never sent can be removed with **Delete This Draft**.

**Record the client's answer**

If the client answers outside the portal, click **Accepted** or **Declined** on a sent quote. Give the name of who **Accepted by** or **Declined by**, tick the **Options taken** (or say **Why** it was declined), and click **Save**. Accepting wins the opportunity, and the built-in **Sales fulfilment** pack creates the [sales order](#deliver-an-order).

### The client accepts in the portal

A sent quote appears in the [client portal](portal.md) under **Quotes** for the contact it's for, and for the company's approvers and admins. They see it without your costs, tick the options they want, type their name, sign on the pad and accept, or decline and say why.

The quote page then shows **Signed in the portal** (or **Declined in the portal**): who signed, when, from where, and a fingerprint (SHA-256) of the revision they agreed to. A quote past its **Valid until** date can't be accepted.

With [document signing](signing.md#quotes) on and **Require a signature to accept quotes** set, clients accept by signing the quote as a PDF instead, and the card links to the signed copy and its audit trail.

### Send a quote for signature

With [document signing](signing.md) on, a sent quote has **Send for Signature**: it opens a draft envelope with the quote's PDF and a signature page, for the quote's contact to sign. When everyone has signed, the quote is accepted. See [Quotes](signing.md#quotes).

## Offer a storefront in the portal {#storefront}

The **storefront** lets clients ask you to quote things from the [client portal](portal.md#ask-for-a-quote-from-the-storefront): catalog products, or generic items such as "New starter laptop" or "Office move", grouped in categories and subcategories, with or without estimated prices. Each request opens an **opportunity** for the client.

Turn on the **Storefront** module under **Settings → Modules** (it needs **Sales and quoting** and **Client portal**), then go to **Sales → Storefront**. You need **configure sales** (`sales:configure`) to set it up; anyone with **view sales** can see its items and requests.

**Settings** tab:

- **Offered To:** **Every client**, or **Only these clients** (and their sub-organizations). Other clients don't see a storefront in their portal.
- **Show estimated prices:** whether prices show, for items that follow this setting.
- **Client users can request:** untick so only client approvers and admins can send requests. Everyone at the client can still browse.
- **Clients can ask for something that isn't listed:** adds a free-text box to the request.
- **Currency:** for generic items and the opportunities made.
- **Default owner:** owns requests from clients without an **Account Manager** on their [account team](crm.md).
- **Intro:** shown at the top of the storefront.
- **Client users' requests need a client approver first:** a client user's request waits for one of the company's client approvers or admins (who are emailed a link) before it reaches you. **Only from** limits that to requests whose first-year estimate (one-time plus 12 months of recurring) is at least an amount; blank means every request. Approvers' and admins' own requests, and requests from companies with no active approver, come straight to you. Unpriced items count as nothing toward the amount.

**Categories:** **New Category** adds a top-level category; **Add Subcategory** adds one under it (two levels). A category with items or subcategories can't be deleted.

**Items:** **New Item** adds one:

- **A catalog product** takes its name, description, unit, billing and price from the [catalog](catalog.md) unless you fill them in. **A generic item** needs a **Name**.
- **Estimated price** (and **Up to**, for a range like $500–$1,500), **Currency**, **Billing** and **Unit**.
- **Price shown:** **As the storefront setting**, **Always show it** or **Never show it**. Costs are never shown to clients.
- **Image:** PNG, JPEG, WebP or GIF, up to 5 MB. With [upload scanning](attachment-scanning.md) on, images are scanned like attachments: clients see one once it's scanned clean, and a quarantined image is never shown (delete it from **Settings → Malware Scanning** to take it off the item).
- **Shown To:** every client offered the storefront, or only some. **Offered** off hides it. An item whose product is retired doesn't show.

**Requests** tab: what clients asked for, newest first, with who asked, the estimate and the status: **Awaiting Client Approval**, **Rejected by Client**, **Requested**, **Quoted** (a quote for its opportunity was sent), **Accepted** (a quote was accepted or the opportunity won), **Cancelled** (by the client) or **Closed** (the opportunity was lost or deleted).

Until a quote is sent, the client can **change** a request (quantities, notes, what isn't listed) or **cancel** it. A change updates the opportunity's value and description and notifies its owner; a cancel closes the opportunity as lost (in the first lost stage, with the note "Cancelled in the portal") and notifies its owner. After that, changes go through the quote.

When a request comes in, Huxley opens an opportunity for the client at the first open stage, with **Source** `Storefront`, the requester as **Contact**, the estimate as its value (lines in another currency left out), and the items and notes in its description. The client's account manager (or the default owner) owns it and gets a notification (**A client asked for a quote from the storefront**, which they can switch off in their notification settings).

**Who's told** is the built-in **Storefront** pack, which Huxley installs at the top organization when **Storefront** is turned on (see [Packs](packs.md#built-in-packs)). Its workflows are yours to change:

- **Tell sales about storefront requests** tells the opportunity's owner about a new request, a change and a cancel. To tell more people about every new request, add an [organization variable](workflows.md#variables-and-secrets) `storefront_also_tell` at the top organization with who to tell, such as `team:<team id>` (or `role:<key>`), or change the workflow.
- **Approve storefront requests** asks the company's client approvers and admins (not whoever asked) when a request waits for approval, on the workflow [approval step](workflows.md#approvals): they decide it in the portal, under **Approvals** or on the request, and are emailed a link when email and the portal's address are set up. The first decision applies: approved, the request goes to sales; rejected, it never does. It waits 30 days.
- **Email clients about storefront approvals** emails the requester when a request that waited is decided. It needs [email](configuration.md) set up and the portal's address.

You can change **Approve storefront requests**, for example to approve small requests by itself (a **Decide a storefront request** step with **Decision** `approved`), or to ask only some of the approvers. Whoever decides must still be a client approver or client admin at the request's company, other than whoever asked: staff, or contacts at another company, can't approve for a client, whatever the approval step names. If no workflow is waiting on a request (say the workflow is off), approvers decide it on the request in the portal as before. Cancelling a request closes its approval.

If someone has taken the pack away, **Sales → Storefront** says it isn't set up, with an **Install** button.

**Draft Quote** (on the request, or **Draft Quote From It** on the opportunity) makes a draft quote with the request's lines: catalog products at the client's price (see [price books](#price-books)), generic items at their estimate, and anything unlisted as a line to price. Review and send it as usual: the client sees it on the request in the portal.

## Give clients their own prices {#price-books}

A **price book** is a named list of product prices, with an optional **discount** off the list price of every product it doesn't list. Give one to a client and its quotes and its [storefront](#storefront) use those prices. Go to **Sales → Price Books**; you need **configure sales** to change them.

- **Own Prices:** add products and their price for the book's clients.
- **Discount (%):** off the list price of the products it doesn't list.
- **Clients:** a client has one price book; picking it here moves it from any other. Sub-organizations use their parent's book unless they have their own.
- **Active:** untick to send its clients back to list prices without losing the book.

A product's price for a client is the book's own price, else the list price less the book's discount, else the list price. New quote lines for a product take that price (you can still change it on the line); lines already on a quote keep theirs. In the storefront, a product item shows the book's own price; a discount applies when the item has no estimate of its own.

## Get a quote reviewed {#internal-review}

Your administrator can set review rules, such as "margin below 20%" or "any line discounted more than 15%". A quote that matches one shows **Needs review** and why, and **Mark Sent** is replaced by **Submit for Review** in the **Review** card.

1. Save the quote and click **Submit for Review**. The rule's reviewers are told.
2. Reviewers open the quote (or **Home → Approvals**) and choose **Approve**, **Request Changes** or **Reject**, with a comment. You're told the outcome.
3. Once approved, **Mark Sent** comes back. Changing the quote afterwards needs a new review.

When a quote is reviewed again, **Changed since** shows only the lines and totals that changed, so reviewers don't start over.

Reviews run through the built-in **Quote review** pack: its **Review quotes before they're sent** workflow asks the reviewers, and **Tell the owner how a quote review went** tells the quote's owner. Change either in the workflow editor, for example to add a second approval above a total. Huxley installs the pack at the top organization, with its triggers on, when **Sales** is turned on. If it's been taken away since, **Sales → Quotes** says **Quote review isn't set up**, and people who can install packs click **Install** there to put it back. See [Packs](packs.md#built-in-packs).

**Send Without Approval** lets someone with **override quote review** (`sales:review:override`) send it anyway, after confirming **Send Anyway**. The quote and the audit log record it.

**Comments:** use the **Comments** card to comment on the whole quote or a line. **Mention someone…** to notify them, **Reply** in a thread, and **Resolve** it when it's settled. Commenting needs `sales:write`, or being a reviewer of the quote's open review.

## Log calls, meetings and tasks

Leads and opportunities have an **Activity** card.

1. Click **Log or Plan Something**.
2. Choose the **Kind**:
   - **Task**: what to do, when it's **Due**, and who it's **For** (you by default). The person is told (by the **Sales notifications** pack's **Tell people about sales tasks they're given** workflow), unless it's you.
   - **Call**: what it was about, how many **Minutes**, and **How it went**.
   - **Meeting**: when it **Starts** and **Ends** (an hour later unless you change it), who it's **For** (you by default) and **Where**. Tick **It's happened** once it has.
   - **Note**: anything worth keeping.
3. Save it.

Each morning, the **Sales notifications** pack's **Remind owners about sales follow-ups** workflow tells owners about their sent quotes that expire in a week, their tasks that fell due since yesterday, and their open deals whose close date was yesterday.

Open tasks stay at the top until you click **Done** (**Reopen** brings one back). Meetings still to come are listed under **Coming up**. Click **Change** on one to move it, give it to someone else, or **Delete Meeting**.

### Meetings in calendars {#meetings-in-calendars}

A meeting is time taken, the same as a ticket's appointment:

- It shows on the [dispatch board](servicedesk.md#use-the-dispatch-board) on its owner's row. Its owner gets a row that week even without a queue (unless the board is showing one queue's members). Click it to open the deal or lead. People who can't see the deal see only the time, marked **Meeting**.
- With [calendar write-back](workforce.md) set up, the Calendar sync pack's **Put sales meetings in calendars** workflow writes the meeting to its owner's Microsoft 365 calendar. The event has the meeting's subject and place, what it's about, its details and a link back. It moves when you change the meeting, moves to the new owner's calendar when it's handed on, and is removed when the meeting is deleted or changed into another kind. Marking a meeting **It's happened** leaves it in the calendar.
- Nobody can be booked on a ticket's appointment during one of their meetings. Nor can a meeting be booked over its owner's ticket appointment: the error says they have one then, but not which ticket. Meetings logged as already happened aren't checked.
- It counts as booked time in [Desk → Projects → Capacity](workforce.md#plan-capacity).
- Huxley's own events aren't counted as extra busy time.

**Sales → Activities** lists your own tasks and meetings: **Overdue**, **Today**, **Coming Up** and **Done Lately**.

### Log email automatically {#logging-email}

You can have emails with clients filed on their contacts, leads and opportunities without copying them in by hand. An administrator sets this up once (see [For administrators](#for-administrators)). Then:

- **BCC the sales mailbox's address** on mail to clients and prospects. Or your administrator can sync a mailbox to it.
- Each message is logged as an email activity on every contact it's from or to, on that client's most recently changed open opportunity, and on open leads with those addresses.
- Addresses that match no one are ignored, and each message is logged once. A sales mailbox never opens tickets.

## Check the forecast

**Sales → Forecast** shows a **Month**, **Quarter** or **Year**; use the arrows to move between periods. For each salesperson, in first-year values:

- **Quota:** what they're expected to win.
- **Won:** deals won with a close date in the period, and the percentage of quota.
- **Commit**, **Best case** and **Pipeline:** open deals expected to close in the period. Best case includes commit, and pipeline includes both. Deals marked **Omitted** don't count.
- **Weighted:** the open deals' value times their probability.
- **Open deals:** how many.

**Set a quota** (needs **configure sales**, `sales:configure`): on a month or quarter, click **Set a Quota**, choose the **Salesperson**, enter the **First-year value to win**, and click **Save**. Set quotas monthly or quarterly, not both. A year shows the total of the quotas within it.

For charts, open **Home → Reports & Dashboards** and the built-in **Sales** dashboard. See [Reports](reports.md).

## Deliver an order

Accepting a quote, in Huxley, in the portal or by signing it, wins its opportunity. The built-in **Sales fulfilment** pack's workflow, *Make the sales order for an accepted quote*, then creates a **sales order** (SO-_n_) with the lines agreed to: the options taken, not the rest. Huxley installs the pack when **Sales** is turned on. To wait for a deposit or an approval first, or to start the project or agreement as well, change that workflow; switch its trigger off to make orders by hand (`POST /api/v1/sales-orders`). **Sales → Orders** lists them (filter by **Status** and **Client**), and the quote links to its order.

The order page shows each line: how much is **Set aside**, **On order** and **Delivered**, and its **State**. From there:

- **Set Aside Stock** reserves what's in stock for the product lines. It takes from the nearest organization above the client that stocks the product, starting with the locations that hold the most. Needs **move stock** (`inventory:write`).
- **Order What's Short** drafts purchase orders, one per vendor, for what's still missing. When they arrive, the parts are set aside for this order. Products with no [vendor](vendors.md) picked in the [catalog](catalog.md), or whose vendor is turned off, are listed with why, so you can pick one or order them yourself. Needs **write purchase orders** (`procurement:write`). See [Purchasing](purchasing.md).
- **Deliver What's Ready** uses what's set aside: it leaves stock and counts as delivered. Services and unstocked lines are delivered with it.
- **Make the Agreement** turns the recurring lines into a new [agreement](agreements.md) for the client: give it a **Name** and **Starts** date and click **Make It**. Needs **manage agreements** (`agreement:manage`).
- **Start a Project** creates the client's [project](projects.md): give it a **Name**, optionally choose a template **From template**, set **Starts**, and click **Start It**. Without a template, the project is laid out from the opportunity's work breakdown: phases, tasks with expected hours, and milestones. Needs **manage projects** (`project:manage`).

When every line is delivered, the order is **Fulfilled**. Click **Close** to finish it.

**Cancel Order** works on an open order nothing has been delivered from. Say **Why** and confirm. Stock set aside for it is released; purchase orders made for it stay as they are.

<Screenshot alt="A sales order page: the Lines table with Set aside, On order, Delivered and State columns, and the Set aside stock, Order what's short, Deliver what's ready, Make the Agreement and Start a Project buttons" />

## For administrators

**Turn the module on:** **Settings → Modules**, **Sales and quoting**.

**Settings → Sales Pipeline** (needs **configure sales**, `sales:configure`; **Quote PDF** needs permission to manage reports):

- **Stages:** **New Stage** adds one with a **Name**, a **Kind** (**Open (worked)**, **Won** or **Lost**) and a **Chance of winning %**. Use the arrows to reorder. A stage with open opportunities can't be removed until they move.
- **Why deals are won** and **Why deals are lost:** the reasons offered when a deal closes.
- **Quote review:** **New Rule** sets when a quote needs review and who reviews it. **Needs review when** is one of **Every quote**, **Margin below (%)**, **First year above (amount)**, **A line discounted more than (%)**, **The client's first quote**, **Includes a product category** (list **Categories** separated by commas) or **An expression is true** (an [expression](expressions.md) over the quote). **Reviewed by** takes `role:<key>`, `team:<id>` or `user:<id>`, separated by commas; the first decision counts. Without a matching rule, quotes go straight out.
- **Quote PDF:** the template quote PDFs use for each provider. **Customize** copies the one in use (Huxley's built-in quote at first), uses the copy and opens it in the [report designer](reports.md#create-a-report); quotes look the same until you publish a change. The designer previews a sample quote, or one of your latest under **Preview With**, and its **Fields** list shows what a template can use: the quote's `record.sections` (lines by heading), `record.options`, `record.scope` (the Scope of Work), `record.intro`, `record.terms`, `record.totals`, the contact, and `org` and `provider` with their addresses. **Edit Template** opens it again, **Use Another Template** picks another published quote report, and **Reset to Default** goes back to the one above or the built-in one. It needs permission to manage reports (`report:manage`). The signature page that [signing](signing.md#quotes) adds follows whichever template is used.
- **Lead and Opportunity Sources:** the choices for a lead's or opportunity's **Source**. Renaming one renames it on the leads and opportunities that use it. Removing one leaves their value alone (it shows as not on the list).

**Packs that power sales automation** (install them from **Settings → Packs**, then switch on each pack's workflow trigger; see [Packs](packs.md)):

- **Quote Review** runs the review when a quote is submitted.
- **Presales scoping** runs **Draft with AI** and **Estimate with AI**. It needs an AI provider set up under **Settings → AI**.
- **Sales email logging** files emails as activities. To set it up, add or edit a mailbox under **Settings → Mailboxes**, set **What it's for** to **Sales email: log messages on contacts and leads**, then install the pack and switch on its trigger.

**Permissions**

| Permission              | What it allows                                                                                                                                                     |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `sales:read`            | See leads, opportunities, the pipeline, quotes, orders and the forecast. Read-only users have it.                                                                  |
| `sales:write`           | Capture and work leads, convert them, and create, change and move opportunities, quotes and orders.                                                                |
| `sales:configure`       | Keep stages, win and loss reasons, review rules and quotas, and set up the storefront.                                                                             |
| `sales:review:override` | Send a quote that needs review without an approved review. It's recorded.                                                                                          |
| `cost:read`             | See costs and margins on quotes, orders and estimates. Without it, saving a quote keeps each line's cost as it was, and a new catalog line takes the catalog cost. |

## Technical details

**API** (see the [API reference](https://docs.usehuxley.io/api/reference/)):

- Leads: `/api/v1/leads`, with `POST /{id}/convert` and `POST /{id}/disqualify`.
- Opportunities: `/api/v1/opportunities`, with `POST /{id}/move` and `GET /{id}/history`.
- Quotes: `/api/v1/quotes`, with `/{id}/send`, `/{id}/decision`, `/{id}/revisions`, `/{id}/pdf`, `/{id}/signature`, `/{id}/review` and `/{id}/comments`.
- Sales orders: `/api/v1/sales-orders`, with `/{id}/allocate`, `/{id}/purchase`, `/{id}/fulfil`, `/{id}/agreement`, `/{id}/project`, `/{id}/close` and `/{id}/cancel`.
- Storefront: `/api/v1/storefront/settings`, `/api/v1/storefront/categories`, `/api/v1/storefront/items` (with `/{id}/image`) and `/api/v1/storefront/requests` (with `POST /{id}/quote`). The portal's side is under `/api/portal/v1/storefront`, including `PUT /requests/{id}` (change), `POST /requests/{id}/cancel` and `POST /requests/{id}/decision` (approvers).
- Price books: `/api/v1/price-books` (and `/{id}`), and `GET /api/v1/orgs/{id}/pricing` for how a client is priced.
- Pipeline settings: `/api/v1/sales/stages`, `/api/v1/sales/reasons`, `/api/v1/sales/review-rules`, `/api/v1/sales/forecast` and `/api/v1/sales/quotas`. Sources: `/api/v1/picklists/sales-sources`.

**Events** for [workflows](workflows.md), for example to tell the account manager when a deal is won or start onboarding:

- Leads and opportunities: `sales.lead.created`, `sales.lead.converted`, `sales.opportunity.created`, `sales.opportunity.updated`, `sales.opportunity.stage_changed`, `sales.opportunity.won`, `sales.opportunity.lost`.
- Activities: `sales.activity.created` and `sales.activity.updated`, each with `activityId`, `kind`, `subject`, `ownerId`, `ownerName`, `leadId`, `opportunityId`, `contactId`, `dueAt`, `startsAt`, `done`, `about` (the deal, lead or contact it's on), `actorId` (who did it) and `link`. `sales.activity.updated` also has `change`, naming what changed: `owner` (with `from` and `to`), `kind`, `subject` and `when`.
- Meetings (for calendars): `sales.meeting.booked`, `sales.meeting.moved` and `sales.meeting.cancelled`, each with `activityId`, `subject`, `userId`, `previousUserId`, `opportunityId`, `leadId`, `startsAt` and `endsAt`.
- Quotes: `sales.quote.created`, `sales.quote.sent`, `sales.quote.accepted`, `sales.quote.declined`, each with `quoteId`, `reference`, `title`, `ownerId`, `link` and the totals. The answers also have `decidedBy` (the name given), `via` (`staff`, `portal` or `signature`), `declineReason` and `actorId`.
- Storefront: `sales.storefront.requested` (it reached sales), with `requestId`, `number`, `orgId`, `orgName`, `contactId`, `requesterName`, `opportunityId`, `opportunityName`, `ownerId`, `status`, `link` (the opportunity, in Huxley), `portalPath` (the request, in the portal), `lines` (`itemId`, `productId`, `name`, `quantity`, `note`), `customRequest`, `note`, `currency`, `amount` and `recurring`. The same fields come with `sales.storefront.approval_requested` (it waits for a client approver; plus `approvers`, the `contact:<id>` targets who may approve it), `sales.storefront.approval_decided` (plus `decision`, `decidedByContactId`, `decidedByName`, both empty when a workflow decided by itself, `decisionNote` and `requesterEmail`, unless they decided it themselves), `sales.storefront.request_changed` (plus `changedBy` and the opportunity's `ownerId`) and `sales.storefront.request_cancelled` (plus `cancelledBy` and `ownerId`).
- Quote review: `quote.submitted_for_review`, `quote.approved`, `quote.changes_requested`, `quote.rejected` (the decisions have the quote's `reference`, `title`, `ownerId`, the reviewer as `by` and their `comment`).
- Orders: `sales_order.created`, `sales_order.fulfilled`, `sales_order.closed`, `sales_order.cancelled`.

**Workflow steps:** workflows can capture and change leads (`core.lead.create`, `core.lead.update`), open, change and move opportunities (`core.opportunity.create`, `core.opportunity.update`, `core.opportunity.move`), add tasks, calls, meetings and notes (`core.sales.activity.create`), read and draft quotes (`core.quote.get`, `core.quote.create_draft`), draft a storefront request's quote (`core.storefront.draft_quote`) and find the day's follow-ups (`core.sales.follow_ups`). See [Workflows](workflows.md#sales-and-projects).

**Reporting data:** the `opportunities`, `quotes` and `sales_activities` sources are available for your own reports and dashboards. See [Reporting data](analytics.md).

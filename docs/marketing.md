# Marketing

The **Marketing** pages are where you plan and track campaigns: newsletters, events, webinars and ads. Choose who each campaign is for from lists of contacts, record how they respond, keep track of who agreed to marketing email, and see the leads and deals a campaign brought in.

**Who this is for:** marketing staff, account managers who run events and newsletters for clients, and administrators who set up how marketing email works.

**Before you start**

- The **Marketing** module must be on. It needs **Clients and contacts**. A campaign's leads, deals and ROI also need **Sales and quoting**.
- To see campaigns and lists you need **view marketing** (`marketing:read`). To create and change them, add members and record consent you need **manage marketing** (`marketing:manage`). The built-in **Marketing** role has both; **Sales** and **Read-only** can view.
- **Settings → Marketing** needs **set up marketing** (`marketing:configure`).

## Campaigns

**Sales → Campaigns** lists your campaigns, active and planned first. Search by name or number (`CMP-12`), and filter by **Status** and **Type**.

**Add a campaign**

1. Go to **Sales → Campaigns** and click **New Campaign**.
2. Give it a **Name**, a **Type** (**Email**, **Event**, **Webinar**, **Advertising**, **Content** or **Other**), a **Status** (**Planned**, **Active**, **Completed** or **Cancelled**) and its **Starts** and **Ends** dates.
3. Fill in the money: the **Budget**, the **Actual cost** so far and the **Expected revenue**, in the campaign's currency.
4. Click **Add Campaign**.

A campaign belongs to your organization (the provider running it) and reaches the contacts of your clients and prospects below it. Click **Edit** on a campaign to change it or delete it; deleting it removes its members, and leads and deals that came from it keep going without a campaign.

## Members and responses

A campaign's **members** are the contacts it's for, each with a status: **Targeted** when added, then **Sent**, **Responded**, **Registered**, **Attended**, **No show**, **Converted**, **Unsubscribed** or **Bounced**.

**Add members**

1. Open the campaign and click **Add Members**.
2. Choose a list under **Everyone on a list** and click **Add List** to add everyone on it now, or search for contacts, click them, and click **Add Chosen**.

Contacts already in the campaign stay as they are. Adding a list takes who's on it at that moment; people added to the list later aren't added to the campaign.

**Record responses:** tick members in the table (or **Select all**), choose a status under **Set status**, optionally add a **Note**, and click **Set Status**. **Remove** takes the ticked members out. The **Responses** card counts members by status; a member counts as having responded once they're **Responded**, **Registered**, **Attended** or **Converted**, and the first time is kept.

## Lists

**Sales → Lists** holds who campaigns can be aimed at.

- A **static** list holds contacts you add by hand: open it, click **Add Contacts**, search and click the contacts, then **Add Chosen**. Tick contacts and click **Remove** to take them off.
- A **dynamic** list is a filter, worked out each time you look at it or add it to a campaign. Combine **Relationship** (client, prospect, partner, vendor), **Company status**, **Companies** (with the organizations below them), **Company tags**, **Contact tags**, **Job title contains**, **With an email address** and **Who opted in**. Every part you set must match. **Who Matches** shows the contacts it finds now.

## Consent and unsubscribes

The contact page has a **Marketing** card when the module is on: their consent, whether their address gets no campaign email, and the campaigns they're in.

- **Consent** is **Opted in**, **Opted out** or **Not recorded**. To record it, choose it, say **How** you got it (**Recorded by staff**, **Imported** or **A form**), add a **Note** such as _Asked at the QBR_, and click **Record**. Every change is kept and audited.
- **Unsubscribes hold for the address.** When someone unsubscribes from a campaign email, their address is suppressed: no campaign email goes to it again, from any campaign, even if the same person is a contact at two companies. Every contact with that address is opted out.
- **Only the person can undo their unsubscribe**, from the unsubscribe page of a campaign email (or a form). Staff can't opt them back in.

**Settings → Marketing** sets the **Consent** rule for campaign email: **Email everyone who hasn't opted out** (the default, usual for email to existing clients) or **Email only contacts who opted in**.

## Leads, deals and ROI

Leads and opportunities have a **Campaign** field (in **New Lead**, on a lead, and in an opportunity's **Details**) for the campaign they came from. Converting a lead keeps its campaign on the new opportunity.

With **Sales and quoting** on and **view sales**, a campaign's **Results** card shows its leads, its opportunities (open, won and lost), the **Won** value, the **Open pipeline**, the **Cost per lead** (actual cost ÷ leads) and the **ROI**: (won − actual cost) ÷ actual cost. Values are first-year values, one-time plus twelve months of recurring, like the pipeline's. Deals in another currency than the campaign's aren't counted, and the card says how many.

## Reports and dashboards

Widgets and reports can use two sources: **Campaigns** (type, status, dates, budget, actual cost, members, responses and, with view sales, the won value) and **Campaign members** (each contact in a campaign, their company and how they responded). **Opportunities** has a **Campaign** field too, for pipeline and win figures by campaign.

## Workflows

Campaigns raise events workflows can start on with an **event** trigger:

| Event                               | When                                                                                               |
| ----------------------------------- | -------------------------------------------------------------------------------------------------- |
| `marketing.campaign.created`        | A campaign is added.                                                                               |
| `marketing.campaign.updated`        | It's changed.                                                                                      |
| `marketing.campaign.status_changed` | Its status changes (`previousStatus` and `status`).                                                |
| `marketing.member.added`            | A contact is added to it (`contactId`).                                                            |
| `marketing.member.status_changed`   | A member's status changes, by hand or by campaign email (`contactId`, `previousStatus`, `status`). |

For example, when a member becomes **Registered** for a webinar, send them the joining link; when they **Attended**, create a follow-up task for their account manager.

## Settings

**Settings → Marketing**:

- **Consent:** who campaign email may go to (see above).
- **Emails a minute:** how fast campaign email goes out, at most.
- **Count opens** and **Count clicks:** both off by default. Opens use a tracking image; clicks go through Huxley first. Only the first open and first click of each recipient are kept.
- **Footer:** shown at the end of every campaign email, such as your postal address (anti-spam laws ask for one).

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

## Campaign email

Send email to a campaign's members from the campaign page. Huxley sends it through the system email set up in **Settings → Email**, at the rate set in **Settings → Marketing**.

**Write an email**

1. Open the campaign. Under **Emails**, type a **Subject** and click **New Email**.
2. Write the **Body** in Markdown: headings, lists, bold, links. Merge fields fill in for each person: `{{contact.firstName}}`, `{{contact.lastName}}`, `{{contact.email}}` and `{{company.name}}` (they work in the subject too).
3. Under **Send to members who are**, tick the statuses it's for, for example **Registered** for a webinar's joining details. Tick none to send it to every member who hasn't unsubscribed or bounced.
4. Click **Save**. The **Preview** shows it as the first member will see it.

Every email ends with the footer from **Settings → Marketing** and an **Unsubscribe** link, and carries a one-click unsubscribe header for mail apps. You can't take these out.

**Send it**

- **Send a Test** sends it once to an address (yourself if you leave **To** empty), with _[Test]_ in the subject. Unsubscribing from a test changes nothing.
- **Send** sends it now, or at the date and time you give under **Send at**. When it starts, Huxley works out who gets it. It skips members with no email address, addresses that unsubscribed or bounced, contacts who opted out and, if **Settings → Marketing** asks for opt-in, contacts who haven't opted in.
- **Cancel Email** stops a scheduled or sending email. Members it hasn't reached yet don't get it.

Once it's scheduled, an email can't be changed. Cancel it and write a new one.

**Delivery** counts who it went to, who was skipped and why, and what failed. **Recipients** lists each person with their status. Members it reaches move from **Targeted** to **Sent**. When the mail server turns an address down for good, the member becomes **Bounced** and the address gets no more campaign email. A failed send is tried again up to five times.

**Opens and clicks** are only counted when **Count opens** or **Count clicks** is on in **Settings → Marketing** at the time the email is sent. Opens are counted with a tracking image, which many mail apps block, so the open count is a low estimate. Clicks go through Huxley first and then on to the link.

**The unsubscribe page.** The link in each email opens a page that asks before it changes anything, because mail scanners open links. Clicking **Unsubscribe** suppresses the address. The page then offers **Subscribe Again**, which is the only way to lift it. The page needs `auth.public_url` to be set and `/hooks/*` to reach the API (it does in the supplied deployments).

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

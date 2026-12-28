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

Send email to a campaign's members from the campaign page. Huxley sends it through the [marketing mailer](#mailer) if you set one up, or else the system email set up in **Settings → Email**, at the rate set in **Settings → Marketing**. It comes from the system email address unless you set a [marketing sender](#sender).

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

### The sender {#sender}

By default campaign email comes from the system email address (**Settings → Email**). To send it from its own address, such as `news@yourmsp.com`, set **Sender** in **Settings → Marketing**:

- **From Name** and **From Address:** who it's from.
- **Reply-To:** where replies go, if not to the From address.
- **Sending Domains:** the From address must be on a domain Huxley already sends or receives for: the system email's or the marketing mailer's domain, or a mailbox's domain. To use another domain, add it here once its SPF and DKIM are set up.

Before you use a new address, set up its domain so receiving servers trust the mail:

1. **SPF.** The domain's SPF record (a TXT record) must allow the server that sends Huxley's email. With Microsoft 365 that's `include:spf.protection.outlook.com`; with another SMTP service, use the include it gives you. A domain has one SPF record: add the include to it rather than adding a second record.
2. **DKIM.** Turn on DKIM signing for the domain at your mail service (Microsoft 365: Defender → Email authentication → DKIM; other services publish CNAME or TXT records for you to add).
3. **DMARC.** Publish a DMARC record (`_dmarc.yourdomain`), starting with `p=none` and a report address, then tighten it once reports show the mail passes.
4. **Send a test** and check the headers at the receiving end: `spf=pass`, `dkim=pass` and `dmarc=pass`.

**Check DNS**, under the sender in **Settings → Marketing**, looks the saved From address's domain up for you: its SPF record, its DKIM key (type the **DKIM Selector** your mail service gave you, such as `selector1`; leave it blank to skip DKIM) and its DMARC record. It shows each record it found, and says what's missing or worth fixing, such as a second SPF record, an SPF record ending in `+all`, a revoked DKIM key or a DMARC policy of `p=none`. It also:

- **Follows the SPF record's includes.** It looks up each `include:` and `redirect=` (and the records they include in turn), lists them under **Includes**, and counts the DNS lookups a receiving server makes to check SPF (`include`, `a`, `mx`, `ptr`, `exists` and `redirect`). Receiving servers allow 10: at 10 it warns that one more include breaks SPF, and over 10 that SPF already fails. An include with no SPF record is an error too, because receiving servers then treat SPF as broken.
- **Checks the DKIM key's strength.** An RSA key of 1024 bits or fewer is an error, and one under 2048 bits a warning: ask your mail service for a 2048-bit key. Ed25519 keys are fine.

It only reads public DNS (TXT records): the domain's own records, and the at most 20 SPF records its SPF record points to. It only checks a domain Huxley sends or receives for, and each person can run it 10 times a minute. It needs **Set up marketing**.

Your mail service must also let Huxley's account send as the address: with Microsoft Graph, give the app **Send As** on that mailbox (or use a shared mailbox it can send as); with SMTP, the login must be allowed to send from it. If it isn't, sends fail and show under **Delivery**.

### The marketing mailer {#mailer}

Bulk email can hurt the reputation of the server that sends it, and with it the delivery of password resets and ticket replies. To keep them apart, give marketing email an account of its own under **Marketing Mailer** in **Settings → Marketing**: an SMTP server (for example a bulk email service's SMTP relay) or a Microsoft 365 app registration, set up the same way as **Settings → Email**. **Send Test Email** tries it without saving. Campaign email and sign-up confirmation emails then go through it; everything else still goes through the system email. **Remove** goes back to the system email. Its password or client secret is stored encrypted, like the system email's, and is never shown again. It needs **Set up marketing**.

The [sender](#sender) still decides who campaign email is from. Without a sender, it comes from the marketing mailer's From address.

### Bounce reports {#bounces}

When a receiving server can't deliver an email after accepting it, it sends a bounce report (a delivery status notification) to the email's return address. Huxley can read these and stop emailing addresses that bounce for good:

1. Add a mailbox under **Settings → Mailboxes** for an address such as `bounces@yourmsp.com`, and set **What it's for** to **Bounce reports**. Huxley fetches it (IMAP or Microsoft Graph) or you forward to it like any mailbox.
2. In **Settings → Marketing**, choose it as the **Bounce Mailbox**.

Campaign email then goes out with a return address of its own for each recipient (the envelope sender, over SMTP): the bounce mailbox's address with a random code after a `+`, such as `bounces+3f9c…@yourmsp.com` (VERP). Bounce reports go to that address, so the mailbox must accept plus addresses (Microsoft 365, Google Workspace and most mail servers do). Each email also gets its own random Message-ID, and the same code in an `X-Huxley-Bounce-Token` header. With Microsoft Graph the return address is always the sending mailbox (Graph can't set another); forward bounce reports from it to the bounce mailbox with a mail rule. Graph keeps the Message-ID and the header, so a report that returns the original headers still names the email.

**Check Plus Addressing**, under **Settings → Marketing**, tests that the bounce mailbox takes plus addresses. Save the bounce mailbox first. It sends a test message through the marketing mailer to the bounce mailbox's address with a random code after a `+`, then watches the mailbox for it, checking again every 10 seconds while the page is open:

- **Works**: the message arrived in the bounce mailbox.
- **Failed**: a bounce report came back for the plus address, so the mail server doesn't take plus addresses, or the message hadn't arrived after 30 minutes (the server dropped it, or Huxley isn't fetching the mailbox). The hint says which, and shows the mailbox's last fetch error if there is one. In Microsoft 365, plus addressing is on unless an administrator turned it off; `Set-OrganizationConfig -DisablePlusAddressInRecipients $false` turns it back on.

Huxley sees the message only when it fetches the mailbox, so the result can take a few minutes. Each person can run the check 3 times a minute, and it needs **Set up marketing**. The test message stays in the mailbox: delete it when you like. Until plus addressing works, reports still match by Message-ID when they return the headers.

The built-in **Marketing bounces** pack reads them: its workflow, _Read bounce reports_, runs `core.marketing.process_bounce` on each message the bounce mailbox receives (`email.received`). Huxley installs it when **Marketing** is turned on. Each report is read once. A permanent failure (status 5.x.x) counts only if the report names an email Huxley sent: it was sent to that email's own return address, or it carries that email's Message-ID or `X-Huxley-Bounce-Token` header (in the returned headers, which most servers include). It then suppresses the address, marks the member **Bounced**, and sets the email's recipient to **Bounced**. Temporary failures (4.x.x) change nothing. Other reports are ignored, so a forged report needs the code or the Message-ID, which only the recipient's mail system saw. Emails sent without a return address code (through Microsoft Graph, or before Huxley used them) can't be matched as surely, because not every report returns the headers: for those, a report for an address a campaign email went to in the last 30 days still counts. Each suppressed address raises `marketing.email.bounced` (with `address`, `status`, `diagnostic`, `campaignIds` and `contactIds`), for workflows that should also tell someone. Messages in a bounce mailbox never open tickets.

### Sign-up forms {#signup-forms}

**Marketing → Sign-Up Forms** makes public pages where people opt in to your email, for a newsletter or an event. Link to a form from your website or an email.

1. Click **New Form**, give it a **Name** (for staff), a **Heading** and the **Consent Text** people agree to, for example _Email me news and offers. I can unsubscribe at any time._ New forms start off.
2. On the form's page, add an **Intro**, choose a static **List** and a **Campaign** new sign-ups join (as **Registered**), and a **Thank-You Text**. **Email a confirmation link first** is on by default (double opt-in). **Ask for a company name** adds a field.
3. Turn it **On** and copy the **Public Link**.

People fill in their email (and name), tick the consent box and click **Sign Up**. With confirmation on, they're emailed a link and nothing is recorded until they follow it; an unconfirmed sign-up expires after 7 days. Once confirmed:

- every contact with that address in the form's organization (or below) is opted in, with the source **A form** and a note naming the form and the time. This also lifts their own earlier unsubscribe. If there's no such contact, one is made at the form's organization.
- they're added to the form's list and campaign.

A form's sign-up can also be offered on a form from **Engine → Forms**, through its [public link](forms.md#share-a-public-link): one form then captures consent and starts a workflow, with the same confirmation email and record of consent.

**Sign-Ups** on the form's page is the record of consent: each address, what they agreed to as it was shown, when they signed up and confirmed, and the IP address and browser they used. The form's page needs `auth.public_url` set and email working (**Settings → Email**, or the [marketing mailer](#mailer)) for the confirmation link. Sign-ups are rate limited per client IP address, and a hidden field catches simple bots.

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

| Event                               | When                                                                                                    |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `marketing.campaign.created`        | A campaign is added.                                                                                    |
| `marketing.campaign.updated`        | It's changed.                                                                                           |
| `marketing.campaign.status_changed` | Its status changes (`previousStatus` and `status`).                                                     |
| `marketing.member.added`            | A contact is added to it (`contactId`).                                                                 |
| `marketing.member.status_changed`   | A member's status changes, by hand or by campaign email (`contactId`, `previousStatus`, `status`).      |
| `marketing.email.bounced`           | A bounce report suppresses an address (`address`, `status`, `diagnostic`, `campaignIds`, `contactIds`). |
| `marketing.email.sent`              | A campaign email has finished sending (`emailId`, `campaignId`, `subject`, `sent`, `skipped`, `failed`, `bounced`). |
| `marketing.signup.confirmed`        | A sign-up form's sign-up is confirmed and recorded (`signupId`, `formId`, `formName`, `listId`, `campaignId`, `contactIds`, `email`, `firstName`, `lastName`, `company`). |
| `marketing.consent.changed`         | A contact's consent changes, however it changed (`contactId`, `status`: `opted_in`, `opted_out` or null, `source`, `note`). |
| `marketing.address.suppressed`      | An address is put on the suppression list: an unsubscribe, bounce, complaint or by staff (`email`, `reason`, `source`, `contactIds` opted out at this organization). |

For example, when a member becomes **Registered** for a webinar, send them the joining link; when they **Attended**, create a follow-up task for their account manager.

Two steps change campaigns from a workflow (both act on campaigns in the run's organization or below):

- **Add to campaign** (`core.marketing.add_to_campaign`) adds contacts (`contact_ids`: one id or a list) or everyone on a list (`list_id`) to a campaign. Give a `status` to set it too, such as `registered` for a webinar sign-up from a form.
- **Set campaign member status** (`core.marketing.set_member_status`) records how members responded: `registered`, `attended`, `no_show`, `converted` and so on, with an optional `note`. Contacts who aren't members are skipped.

For example, a workflow on your webinar platform's attendance webhook can mark each attendee **Attended**.

More steps for lists, campaigns and campaign email (all act at the run's organization or below):

- **Add to list** and **Remove from list** (`core.marketing.add_to_list`, `core.marketing.remove_from_list`) change a static list's contacts.
- **Add a campaign** (`core.campaign.create`) and **Set campaign status** (`core.campaign.update_status`).
- **Schedule a campaign email** (`core.marketing.schedule_email`) schedules a draft, or writes and schedules a new one. Consent, unsubscribes and suppressions apply as they do to any campaign email.
- **Campaign email recipients** (`core.marketing.email_recipients`) lists who an email went to, such as who didn't open it. With `marketing.email.sent` and a delay, that's a follow-up to non-openers three days later.
- **Opt out of marketing** (`core.marketing.opt_out`) opts contacts out, for example when someone asks on a ticket. A workflow can only opt people **out**: no step opts anyone in or records their consent. That comes from the person (a sign-up form, or their email's link) or from staff.

## Settings

**Settings → Marketing**:

- **Consent:** who campaign email may go to (see above).
- **Emails a minute:** how fast campaign email goes out, at most.
- **Count opens** and **Count clicks:** both off by default. Opens use a tracking image; clicks go through Huxley first. Only the first open and first click of each recipient are kept.
- **Footer:** shown at the end of every campaign email, such as your postal address (anti-spam laws ask for one).
- **Sender:** the From name and address, Reply-To and extra sending domains for campaign email, and **Check DNS** (see [The sender](#sender)).
- **Marketing Mailer:** an SMTP or Microsoft 365 account just for marketing email (see [The marketing mailer](#mailer)).
- **Bounce Mailbox:** the mailbox bounce reports arrive in, and **Check Plus Addressing** (see [Bounce reports](#bounces)).

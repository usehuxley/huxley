# Huxley basics

This page shows you how to sign in to Huxley and find your way around: the navigation, tabs, search, notifications and your profile. It applies to every part of Huxley, so read it first, then go to the guide for your work from the [Introduction](index.md#find-your-guide).

**Who this is for:** everyone who signs in to Huxley as a member of staff. Clients use the separate [client portal](portal.md).

## Sign in

Your administrator creates your account and tells you which way to sign in. Open your Huxley's web address and use one of these:

- **Email and password, then a passkey.** Type your **Email** and **Password** and click **Sign In**. Huxley then asks you to confirm it's you with your **passkey**: your fingerprint, face, device PIN or a security key. Click **Use a Passkey** and follow your browser's prompt.
- **Sign in with a Passkey.** Skips the password: your passkey alone signs you in.
- **Sign in with** your company's provider (for example **Sign in with Microsoft**). This is single sign-on (SSO): you sign in with your work account, and your provider handles the extra checks.

<Screenshot alt="The Huxley sign-in page: Email and Password fields, the Sign In button, and below the 'or' divider the Sign in with a Passkey button and a Sign in with Microsoft button" />

### Your first sign-in

If you sign in with a password, Huxley requires a passkey as well. There's no way to turn this off.

1. Sign in with the email and password your administrator gave you.
2. Huxley opens **Set Up Your Passkey**, a short wizard on its own page. Nothing else in Huxley opens until you finish it, but you can **Sign Out**.
3. Click **Get Started**, give the passkey a name (Huxley suggests one, such as "Chrome on Windows"), type your **Password** and click **Create Passkey**. Follow your browser's prompt.
4. Huxley shows ten **recovery codes**. Save them somewhere safe, such as a password manager. Each one signs you in once if you lose your passkey.
5. Click **Continue to Huxley**. You land on the page you were going to.

If the prompt is closed, times out or your device can't make a passkey, the wizard says so: click **Try Again**, or use a security key or your phone instead. A device needs a fingerprint reader, face unlock or a PIN set up to hold a passkey.

::: tip
Add a second passkey from your profile, for example on your phone or a security key, so losing one device doesn't lock you out.
:::

If you sign in with single sign-on, your administrator may still require a passkey in Huxley. If so, the same wizard opens after you sign in. It doesn't ask for a password: your single sign-on in the last 5 minutes confirms it's you. If it's been longer, click **Sign In Again**: your provider asks you to sign in once more, and you come back to the wizard to finish.

The same applies when you add another passkey later from your profile: within 5 minutes of signing in with single sign-on, no password is needed. After that, click **Sign In Again** (or type your password, if you have one). Signing in again ends the session you started from and gives you a new one, so you stay on your profile; your other devices stay signed in. If it says your provider didn't say when you signed in, ask an administrator: the provider needs a setting changed.

### If you can't sign in

- **Forgot your password?** Click **Forgot Password?** on the sign-in page and follow the emailed link. The link only appears when your Huxley can send email.
- **Lost your passkey?** After your password, click **Use a Recovery Code** and type one of your saved codes.
- **Lost your passkeys and your recovery codes?** Ask an administrator. They remove your passkeys, and you add a new one at your next sign-in.

Administrators: see [Users and access](accounts.md#signing-in) for passwords, passkeys, single sign-on and multi-factor rules.

## Find your way around

Huxley's screen has three parts:

- **The rail**, the strip down the left side, holds the **spaces**: **Home**, **Clients**, **Desk**, **Sales**, **Advisory**, **Business** and **Engine**. At the bottom are the **Notifications** bell, the **Settings** gear and your account button.
- **The menu** next to the rail (on wide screens) lists the pages of the space you're in, sometimes in labelled groups. For example, **Business** has **Finance**, **Supply** and **Team**.
- **The top bar** holds the menu button, the **Search or jump…** box and your open **tabs**. The page you're working on fills the rest.

You only see the spaces, pages and settings your roles allow and your organization has turned on. A space with nothing in it for you doesn't appear, so your rail may be shorter than someone else's.

<Screenshot alt="The Huxley window with its parts labelled: the rail on the left (Home, Clients, Desk, Sales, Advisory, Business, Engine, then the bell, the Settings gear and the account button at the bottom), the Desk menu beside it with its Service desk, Projects and Development groups, and the top bar with the Search or jump box and three open tabs" />

| Space | What's in it | Guides |
|---|---|---|
| **Home** | Your Home page, **My Work**, **My Time**, **Links**, **Reports & Dashboards**, **Approvals**, **Notifications** and the **Assistant** | This page, [Links](links.md), [Reports](reports.md), [The assistant](assistant.md) |
| **Clients** | **Clients**, **Providers**, **Assets** and **Knowledge** | [Clients and contacts](crm.md), [Assets](assets.md), [Knowledge base](knowledge.md) |
| **Desk** | **Tickets**, **Dispatch**, **Changes**, **Projects** and **Development** | [Service desk](servicedesk.md), [Changes and problems](changes.md), [Projects](projects.md), [Development](development.md) |
| **Sales** | **Pipeline**, **Forecast**, **Leads**, **Quotes**, **Orders**, **Activities**, the **Storefront** and the **Catalog** | [Sales and quoting](sales.md), [Product catalog](catalog.md) |
| **Advisory** | Advisory (business reviews, standards) and Compliance (programs, risks, policies, controls) | [Advisory](advisory.md), [Compliance](compliance.md) |
| **Business** | **Billing**, **Expenses**, **Vendors**, **Purchasing**, **Inventory**, **People**, **Skills**, **Certifications** and **Timesheets** | [Invoicing](billing.md), [Expenses](expenses.md), [Vendors](vendors.md), [Purchasing](purchasing.md), [Inventory](inventory.md), [Workforce](workforce.md) |
| **Engine** | Automation: **Workflows**, **Forms**, **Scripts**, **Runs**, **Integrations** and more | [Workflows](workflows.md) and the **Automation** section of this site |
| **Settings** (the gear) | Organizations, users, roles, security and each module's settings | [Users and access](accounts.md) and the **Administration** section |

**The menu button** (the three lines at the left of the top bar) hides or shows the menu on a wide screen, and Huxley remembers your choice. On a narrower screen the menu is hidden, and the same button opens it. On a phone, the rail moves to the bottom of the screen, and the bell and your account button move to the top bar.

### Home

**Home** is where you start each day. It greets you, and below the greeting shows your **Home dashboard**: a dashboard your administrator chose for you, your team, your role or your organization (see [Home dashboards](analytics.md#home-dashboards)). Until one is chosen, it's the built-in Home dashboard, and what's on it depends on what you do:

- If you work tickets: counters for **Need attention**, **Assigned to you**, **Unassigned** and **Waiting on your approval**, then **Needs You Now**: your tickets with a missed SLA, a new reply or a deadline coming up.
- **Waiting on Your Approval**: workflow steps that need you to approve them. They're also under **Home → Approvals**.
- **Runs You Started**: your recent workflow runs.
- If you don't work tickets: **Get Started**, with where to go first.

A Home dashboard can hold any widgets, with your own numbers, and these panels of your own work.

If your administrator allows it, **Choose My Home Dashboard** (top right of Home) lets you pick any dashboard you can see instead, or go back to the one assigned to you.

**Home → My Work** lists the tickets assigned to you, those waiting in your teams, and those in your queues. See [Service desk](servicedesk.md).

### Tabs

When you open a record, such as a ticket, a client, a quote or an invoice, Huxley adds it as a tab in the top bar, like tabs in a browser. Use them to switch between the things you're working on.

- Click a tab to go back to it. Drag tabs to reorder them.
- **Pin** a tab to keep it at the front. **Close all tabs** (the button at the end of the tab bar) leaves pinned tabs open.
- Huxley keeps up to 12 tabs and drops the oldest unpinned one when you open more.
- A ticket's tab shows a ring counting down to its SLA deadline.
- A dot on a tab means unsaved changes in an editor. Huxley asks before closing it.

Your tabs are kept in your browser, so they're still there when you come back.

## Search and jump

Press `Ctrl+K` (`⌘K` on a Mac), or click **Search or jump…** in the top bar.

- Type at least two characters to find tickets (by title or number, such as `T-1042`), clients, contacts, workflows and people. Pick a result to open it.
- Or type a command, such as **Go to Workflows**, to jump to a page.

Search only finds what you're allowed to see. See [Search and shortcuts](search.md) for what each kind matches on.

<Screenshot alt="The search box open over the Home page, with 'acme' typed and results grouped under Ticket, Client and Contact" />

## Lists, filters and saved views

Many pages that list things, such as tickets, clients or invoices, have a search box and filters above the list.

On **Desk → Tickets** you can also save a set of filters as a **view**:

1. Pick a view tab, such as **Unassigned** or **All Open**, and set the filters you want (priority, queue, client or search words).
2. Click **Save View**, give it a **Name** and click **Save**.

Saved views appear as tabs beside the built-in ones. If you're allowed to, tick **Share with everyone** so your colleagues see it too. To remove one, open it and click **Delete View**.

You can also change how the ticket page itself is laid out: see [Service desk](servicedesk.md).

## Notifications

The bell on the rail shows how many notifications you haven't read. Click it to open **Notifications**.

- **Mark Read** marks one notification read; **Mark All Read** marks them all.
- **Notification Settings** opens your profile, where you choose, for each kind of notification, whether you get it **In Huxley**, by **Email**, or both. Security notices, such as a new passkey on your account, always come both ways.

If you're allowed to send notifications to others, **Send Notification** and **Sent Notifications** are here too. See [Users and access](accounts.md#notifications).

## Your account and profile

Click your account button at the bottom of the rail for:

- **Theme**: **System** (follow your computer's light or dark setting), **Light** or **Dark**.
- **Profile and Security**: your profile page.
- **Keyboard Shortcuts**: the list of shortcuts.
- **Sign Out**.

Your organization's colours and logo come from its theme; see [Themes and branding](theming.md).

**Your Profile** is where you manage:

- **Email**: verify your email address.
- **Notifications**: how you're notified (above).
- **Change Password**: changing it signs you out everywhere else.
- **Passkeys**: add or remove passkeys. You can't remove your last one while you sign in with a password.
- **Recovery Codes**: how many you have left, and **New Recovery Codes** to create a fresh set. They're shown only once, so store them straight away.
- **API Tokens**: for scripts and tools that call Huxley's [API](api.md) as you.
- **Connected Apps**: apps you've allowed to act as you, such as AI clients using the [MCP server](mcp.md). **Disconnect** stops one at once.
- **Active Sessions**: where you're signed in. **Sign Out** ends a session on another device.
- **Skills and Certifications**, when your organization uses [Workforce](workforce.md): rate your skills and keep your certifications current, so dispatch sends you the right work.

## Keyboard shortcuts

Press `?` anywhere outside a text field, or pick **Keyboard Shortcuts** from your account menu, to see them all. The most useful:

| Keys | Does |
|---|---|
| `Ctrl+K` / `⌘K` | Search or jump |
| `Alt+Shift+1` … | Go to the first, second, … space on the rail |
| `Alt+1` … `Alt+8` | Open that tab |
| `Alt+[` / `Alt+]` | The previous / next tab |
| `Alt+↑` / `Alt+↓` | The previous / next page in the menu |
| `Ctrl+S` / `⌘S` | Save the draft, in an editor |

The full list is in [Search and shortcuts](search.md#keyboard-shortcuts).

<Video title="A tour of Huxley" summary="2–3 minutes: sign in with a passkey, look at Home, move between spaces on the rail, open a ticket and a client as tabs, search with Ctrl+K, check notifications, switch to dark mode from the account menu" />

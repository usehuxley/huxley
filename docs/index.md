# Huxley

Huxley is the platform a managed service provider (MSP) runs its business on. Your technicians work tickets and look after client assets in it, your sales and billing staff quote, order and invoice in it, and your automation builders connect it to the other tools you use and automate the repetitive work.

Everything in Huxley belongs to an **organization**. Your MSP is the top organization and each client is an organization below it, so the same Huxley holds your own work and every client's. What you see depends on your **roles**: an administrator gives you roles in the organizations you work with, and Huxley shows only the parts you're allowed to use.

Huxley is made of **modules**, such as the service desk, sales or billing. An administrator turns on the ones your MSP uses, so your Huxley may not have every part described here.

<Screenshot alt="The Huxley Home page for a technician: the rail on the left with Home selected, the greeting, the four counters (Need attention, Assigned to you, Unassigned, Waiting on your approval) and the Needs you now list" />

## Find your guide

New to Huxley? Start with [Huxley basics](basics.md): signing in, finding your way around, search, notifications and your profile. Then pick what you do:

| You are… | Start with |
|---|---|
| A **technician or dispatcher** working tickets | [Service desk](servicedesk.md), then [Clients and contacts](crm.md), [Assets](assets.md), [Knowledge base](knowledge.md) and the [Credential vault](vault.md) |
| A **project manager or engineer** on client projects | [Projects](projects.md) and [Changes and problems](changes.md); for software work, [Development](development.md) |
| An **account manager** looking after clients | [Clients and contacts](crm.md), [Client health](health.md), [Satisfaction and NPS](csat.md) and [Agreements](agreements.md) |
| In **sales** | [Sales and quoting](sales.md), the [Product catalog](catalog.md) and [Agreements](agreements.md) |
| In **billing or finance** | [Invoicing](billing.md), [Expenses](expenses.md), [Agreements](agreements.md), and [QuickBooks Online](quickbooks.md) or [Xero](xero.md) |
| Handling **stock and purchasing** | [Inventory](inventory.md), [Purchasing](purchasing.md) and [Vendors](vendors.md) |
| An **HR or team lead** | [Workforce](workforce.md): people, skills, certifications, time off and timesheets |
| A **virtual CIO or compliance lead** | [Advisory](advisory.md) and [Compliance](compliance.md) |
| Building **reports and dashboards** | [Reports](reports.md) and [Reporting data](analytics.md) |
| A Huxley **administrator** | [Users and access](accounts.md), [Security](security.md), [Themes and branding](theming.md) and [Provisioning (SCIM)](scim.md) |
| An **automation builder** | [Your first workflow](getting-started.md), then [Workflows](workflows.md), [Integrations](integrations.md), [Forms](forms.md) and [Scripts and runners](runners.md) |
| Using **AI** in Huxley | [AI providers and steps](ai.md), [The assistant](assistant.md) and the [MCP server](mcp.md) |
| **Running the Huxley server** | [Installing](installation.md), [Configuration](configuration.md), [Operations](operations.md) and [Backup and restore](backup.md) |
| A **developer** using the API | [API](api.md) and the [API reference](https://docs.usehuxley.io/api/reference/) |
| A **client** using your MSP's portal | [Client portal](portal.md) |

## What Huxley does

- **Service desk.** Tickets from email, the client portal and your own staff, with queues, support tiers, SLAs, dispatch and time tracking. See [Service desk](servicedesk.md).
- **Clients and their systems.** Companies, contacts, assets, documentation and passwords, kept per client. See [Clients and contacts](crm.md), [Assets](assets.md), [Knowledge base](knowledge.md) and [Credential vault](vault.md).
- **Business.** Sales pipeline and quotes, agreements, inventory and purchasing, invoicing, expenses and your team. See the **Business** section of this site.
- **Advisory and compliance.** Business reviews, standards, risks, policies and compliance programs for your clients and yourself. See [Advisory](advisory.md) and [Compliance](compliance.md).
- **Client portal.** A separate website where your clients' contacts raise and follow their tickets and, depending on their role, see their quotes, invoices and projects. See [Client portal](portal.md).
- **Automation.** Workflows that run against the systems you and your clients use, started by a schedule, an event in Huxley, a form or another system. They're built in a visual editor, as YAML or [from code](workflows.md#workflows-as-code), and every run is recorded step by step. See [Workflows](workflows.md).
- **AI.** Your own AI provider and key: AI steps in workflows, the [assistant](assistant.md), and an [MCP server](mcp.md) for AI clients like Claude Code.

## For automation builders

The automation engine has its own building blocks:

- **[Workflows](workflows.md).** Documents in the Huxley Workflow Format (HWF): what starts them, the steps they run, and what they return.
- **[Integrations](integrations.md).** APIs imported from their OpenAPI specs, with connections holding their credentials. Microsoft Graph and Slack are built in.
- **[Forms](forms.md).** Forms that start workflows, for your staff or through public links.
- **[Scripts](runners.md).** PowerShell, Python and JavaScript, run in sandboxes on your runners.
- **[Datasets](datasets.md).** Typed tables of data kept in Huxley, such as every client's Microsoft 365 users, synced from integrations.
- **[Packs](packs.md).** Signed bundles of workflows, forms, scripts and more, to share between instances.
- **[Folders](folders.md)** and **[engine projects](engine-projects.md).** Ways to organize what you build.

[Your first workflow](getting-started.md) takes you from an empty organization to a published workflow that a form starts, in about ten minutes.

The HWF JSON Schema is at [`/schemas/hwf/v1.json`](/schemas/hwf/v1.json). Point your editor at it to get autocomplete for workflow files.

## Setting up Huxley

Huxley runs on your own servers. [Install it](installation.md) with Docker Compose (or on [Kubernetes](kubernetes.md)); the setup wizard then walks the first owner through their account, your company, email, the modules to use and the built-in packs. After that, an administrator can change the modules under **Settings → Modules**, adds people under **Settings → Users** (see [Users and access](accounts.md)) and invites your clients to the [portal](portal.md).

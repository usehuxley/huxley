# Architecture Decision Records

Decisions that shape Huxley. Add a new ADR by copying `0000-template.md` with the next number. To change a decision, write a new ADR that supersedes the old one rather than editing history.

| # | Decision | Status |
|---|---|---|
| [001](0001-rust-monolith-binary-with-role-subcommands.md) | Rust monolith binary with role subcommands | Accepted |
| [002](0002-postgresql-backed-job-queue-valkey-optional.md) | PostgreSQL-backed job queue, Valkey optional | Accepted |
| [003](0003-journal-based-durable-execution.md) | Journal-based durable execution | Accepted |
| [004](0004-hwf-as-the-single-canonical-workflow-format.md) | HWF as the single canonical workflow format | Accepted |
| [005](0005-minijinja-for-expressions.md) | minijinja for expressions | Accepted |
| [006](0006-cedar-for-authorization-evaluation.md) | Cedar for authorization evaluation | Accepted |
| [007](0007-scripts-run-only-in-isolated-runners.md) | Scripts run only in isolated runners | Accepted |
| [008](0008-datasets-as-generated-typed-tables.md) | Datasets as generated typed tables | Accepted |
| [009](0009-separate-sveltekit-apps-for-staff-and-portal.md) | Separate SvelteKit apps for staff and portal | Accepted |
| [010](0010-single-owner-instances-with-org-tree-tenancy.md) | Single-owner instances with org-tree tenancy | Accepted |
| [011](0011-system-automations-ship-as-packs-of-workflows.md) | System automations ship as packs of workflows | Accepted |
| [012](0012-mit-compatible-dependencies-only.md) | MIT-compatible dependencies only | Accepted |
| [013](0013-on-prem-execution-through-integrations.md) | On-prem execution through integrations | Accepted (extended by 117) |
| [014](0014-huxley-generates-invoices-accounting-systems-are-the-system.md) | Huxley generates invoices; accounting systems are the system of record | Accepted |
| [015](0015-opentelemetry-as-the-only-instrumentation-standard.md) | OpenTelemetry as the only instrumentation standard | Accepted |
| [016](0016-typescript-sdk-compiles-to-hwf-at-build-time.md) | TypeScript SDK compiles to HWF at build time | Accepted |
| [017](0017-toggleable-feature-modules.md) | Everything outside the core platform is a toggleable feature module | Accepted |
| [018](0018-envelope-encryption-with-config-kek-and-per-provider-deks.md) | Envelope encryption with a configured KEK and per-provider-org data keys | Accepted |
| [019](0019-sso-account-linking-and-role-sync.md) | SSO account linking, role sync, and MFA trust | Accepted |
| [020](0020-structured-control-flow-in-hwf.md) | Structured control flow in HWF | Accepted |
| [021](0021-workflow-engine-execution-model.md) | Workflow engine execution model | Accepted |
| [022](0022-visual-workflow-editor-as-nested-blocks.md) | The visual workflow editor shows nested blocks, not a free-form graph | Superseded by 034 |
| [023](0023-integration-definitions-from-openapi.md) | Integration definitions come from OpenAPI through a tolerant importer | Accepted |
| [024](0024-callbacks-hand-their-url-over-in-the-step.md) | A callback step hands its URL over itself | Accepted |
| [025](0025-runner-identity.md) | Runners prove who they are with client certificates from Huxley or from you | Accepted |
| [026](0026-kubernetes-jobs-sandbox.md) | On Kubernetes, scripts run as confined Jobs, with egress through a proxy enforced by NetworkPolicy | Accepted |
| [027](0027-per-organization-connections.md) | One partner connection serves every client through organization variables | Accepted |
| [028](0028-packs.md) | Packs are signed zips whose manifest lists every file's hash | Accepted |
| [029](0029-datasets-as-managed-tables.md) | Datasets are managed tables whose DDL the database generates | Accepted |
| [030](0030-mcp-tools-call-the-api.md) | MCP tool calls go through the API, as the user | Accepted |
| [031](0031-ai-providers-bring-your-own-key.md) | AI providers are per organization, bring your own key | Accepted |
| [032](0032-oauth-for-mcp-clients.md) | Huxley is the OAuth authorization server for its own MCP endpoint | Accepted |
| [033](0033-lookups-are-recorded-per-run.md) | A run records each `lookup()` answer the first time it asks | Accepted |
| [034](0034-workflow-canvas-with-derived-edges.md) | The visual workflow editor is a SvelteFlow canvas whose edges come from the document | Accepted |
| [035](0035-crm-records-belong-to-organizations.md) | CRM records belong to organizations; contacts can link to several | Accepted |
| [036](0036-tickets-types-statuses-and-queues.md) | Tickets, with per-type statuses, service queues and a priority matrix | Accepted |
| [037](0037-sla-clocks.md) | SLAs as per-ticket clocks over a snapshot calendar | Accepted |
| [038](0038-email-intake.md) | Email intake: mailboxes, stored messages, and email to ticket as a step | Accepted |
| [039](0039-agreement-coverage.md) | Agreements evaluate time on demand, one agreement per entry | Accepted |
| [040](0040-portal-realm.md) | The client portal is a separate realm: its own accounts, sessions and API | Accepted |
| [041](0041-semantic-data-layer.md) | A semantic data layer: a catalog of sources and a query spec compiled to SQL | Accepted |
| [042](0042-hwf-v1-frozen.md) | HWF v1 is frozen; later changes only add | Accepted |
| [043](0043-csat-surveys.md) | Satisfaction surveys are sent by a workflow step and answered by link or in the portal | Accepted |
| [044](0044-client-health.md) | Client health is a weighted average of the factors that have data | Accepted |
| [045](0045-dashboard-publishing.md) | Dashboards are published by approving a snapshot for an audience | Accepted |
| [046](0046-sentiment.md) | Sentiment is judged by a workflow and recorded by a step | Accepted |
| [047](0047-ai-triage.md) | AI triage is measured by running its own workflow on labeled samples | Accepted |
| [048](0048-dispatch-recommendations.md) | Dispatch recommendations are a transparent score, not a model's guess | Accepted |
| [049](0049-skill-gaps.md) | Skill gaps are computed from requirements, not guessed | Accepted |
| [050](0050-ticket-insights.md) | Ticket insights: an AI summary by workflow, similar tickets by embedding | Accepted |
| [051](0051-auto-documentation.md) | Auto-documentation drafts; people decide | Accepted |
| [052](0052-report-export.md) | Reports export without new dependencies, and schedule as workflows | Accepted |
| [053](0053-assistant-v2.md) | Assistant v2: tool groups by module, and context from where it's opened | Accepted |
| [054](0054-change-management.md) | Changes extend change tickets; approval is a workflow | Accepted |
| [055](0055-problem-management.md) | Problems extend problem tickets; incidents link to them | Accepted |
| [056](0056-projects.md) | Project tasks are tickets; budgets burn from time on them | Accepted |
| [057](0057-project-scope-and-views.md) | Scope changes are client-approved through a workflow; template workflows are filtered events | Accepted |
| [058](0058-project-capacity.md) | Capacity is computed from schedules, appointments and task estimates | Accepted |
| [059](0059-project-status-reports.md) | Status reports are drafted by a pack and shared by a person | Accepted |
| [060](0060-code-editor.md) | One CodeMirror 6 editor, loaded on demand | Accepted |
| [061](0061-calendar-sync.md) | Calendar sync reads free/busy, through connections and a pack | Accepted |
| [062](0062-calendar-write-back.md) | Appointments are written to calendars by an event-driven workflow | Accepted |
| [063](0063-sales-pipeline.md) | Leads live at the provider, opportunities at the client; stages are instance-wide | Accepted |
| [064](0064-quotes.md) | A quote is one editable document; each send keeps a revision | Accepted |
| [065](0065-quote-signing.md) | Clients answer quotes in the portal with a typed name and a drawn signature | Accepted |
| [066](0066-quote-review.md) | Quotes are reviewed internally by rules, a workflow and a third approval outcome | Accepted |
| [067](0067-inventory.md) | Inventory is a ledger of movements over stock per item, location and lot | Accepted |
| [068](0068-purchasing.md) | Purchase orders are approved by a threshold and received through inventory movements | Accepted |
| [069](0069-sales-orders.md) | Accepted quotes become sales orders, fulfilled through inventory and purchasing and handed off by the API | Accepted |
| [070](0070-sales-activities.md) | Sales activities live with their records, and sales email is logged from a mailbox by a workflow | Accepted |
| [071](0071-forecasting.md) | The forecast is first-year value by forecast category against monthly or quarterly quotas, and sales reporting uses the analytics sources | Accepted |
| [072](0072-presales-scoping.md) | Presales scoping drafts a templated Scope of Work with a workflow, keeps people's edits, and travels with the quote | Accepted |
| [073](0073-presales-estimates.md) | Estimates are three-point hours by priced role plus a sized bill of materials, drafted by the scoping pack and assembled into the quote | Accepted |
| [074](0074-scope-to-project.md) | A won deal's project is laid out from its scoped work breakdown, and the scope tracks estimate against actual | Accepted |
| [075](0075-invoicing.md) | Invoices are generated per client and currency from marked sources, drafts until approved, corrected by credit memos | Accepted |
| [076](0076-invoice-review.md) | Invoices are reviewed on the quote review model, and an approved review approves the invoice | Accepted |
| [077](0077-accounting-sync.md) | Accounting sync: Huxley prepares and tracks, a pack's system workflow creates | Accepted |
| [078](0078-payment-status.md) | Payment status comes back through the sync pack; Huxley keeps client balances and credit holds | Accepted |
| [079](0079-expenses.md) | Expenses are entries placed like time, with receipts kept beside them | Accepted |
| [080](0080-receipt-reading.md) | AI reads receipts into a suggestion the person confirms | Accepted |
| [081](0081-expense-reports.md) | Expense reports go to the person's team leads through an approval workflow | Accepted |
| [082](0082-expense-billing.md) | Approved billable expenses are billing sources; projects keep an expense budget | Accepted |
| [083](0083-reimbursement.md) | Expenses are paid back as a bill to the person through the accounting packs | Accepted |
| [084](0084-card-transactions.md) | Card charges are imported, deduplicated by bank ID, and matched to the cardholder's expenses | Accepted |
| [085](0085-retention.md) | A daily sweep enforces retention; the audit log is exported, not pruned | Accepted |
| [086](0086-audit-sealing.md) | Audit records are sealed into the hash chain after commit | Accepted |
| [087](0087-audit-streaming.md) | The audit log is streamed to SIEMs over HTTPS, in chain order | Accepted |
| [088](0088-scim-provisioning.md) | SCIM provisioning hangs off sign-in providers; groups are teams | Accepted |
| [089](0089-kubernetes-worker-pools-pgbouncer.md) | A Helm chart with worker pools by job class, KEDA, and PgBouncer | Accepted |
| [090](0090-client-address-and-shared-rate-limits.md) | Configurable client address behind CDNs; rate limits shared in PostgreSQL | Accepted |
| [091](0091-metrics-dashboards-alerts.md) | Application metrics over OpenTelemetry, with Grafana dashboards and tested alert rules | Accepted |
| [092](0092-cloud-templates.md) | Terraform templates for AWS, Azure and DigitalOcean; AWS KMS for the key-encryption key | Accepted |
| [093](0093-pack-registries.md) | Pack registries are static, hash-pinned indexes, optionally signed | Accepted |
| [094](0094-upload-scanning.md) | Uploads are scanned for malware by an operator-configured scanner (off, ClamAV or MetaDefender) | Accepted |
| [095](0095-prompt-injection.md) | Acting on AI output needs an approval, and outside text is fenced | Accepted |
| [096](0096-compliance-frameworks.md) | Compliance frameworks are imported, immutable catalogs; one control set maps across them | Accepted |
| [097](0097-compliance-programs.md) | A compliance program's requirement status is derived from its controls' implementation | Accepted |
| [098](0098-matrix-signoff.md) | Clients sign off the responsibility matrix in the portal; the sign-off keeps what they signed | Accepted |
| [099](0099-compliance-evidence.md) | Compliance evidence is append-only; control tests are workflows that record results | Accepted |
| [100](0100-evidence-requests.md) | Evidence asked of clients becomes evidence only once staff accept it | Accepted |
| [101](0101-risk-register.md) | Risks are scored on configurable matrices; only the client accepts a risk, and acceptance lapses | Accepted |
| [102](0102-assessments.md) | Assessments start from the controls' suggestions and freeze when completed; findings are the POA&M | Accepted |
| [103](0103-questionnaires.md) | Questionnaire answers are suggested from controls by shared words, and always confirmed by a person | Accepted |
| [104](0104-auditor-links.md) | Auditors read a program through a short-lived, hashed, audited link, not an account | Accepted |
| [105](0105-policies.md) | Policies are versioned with approval; people attest the published version, and a new version asks again | Accepted |
| [106](0106-vendor-risk.md) | Vendor risk is kept per organization, apart from purchasing vendors | Accepted (amended by 132) |
| [107](0107-advisory-profiles-and-standards.md) | Client profiles and tiers per client, and an instance-wide standards library kept by key | Accepted |
| [108](0108-alignment-checks-and-score.md) | Alignment is current state per client and standard, set by reviews and checks, and scored by priority | Accepted |
| [109](0109-advisory-plans.md) | Recommendations are decided one by one, by the client in the portal or recorded by staff, and link to the work made from them | Accepted |
| [110](0110-advisory-budget.md) | Budgets are computed from agreements, the plan, the lifecycle forecast and hand-kept lines, never stored | Accepted |
| [111](0111-business-reviews.md) | Business reviews are assembled into a snapshot from live data and frozen at delivery; cadence creates them ahead of time | Accepted |
| [112](0112-advisory-dashboards-and-assistance.md) | Advisor and compliance dashboards are live queries; AI drafts cite numbered facts from the snapshot; meeting times come from staff calendars only | Accepted |
| [113](0113-snippets.md) | Snippets are versioned library text read with `snippet()`, recorded per run like lookups | Accepted |
| [114](0114-interface-changes-and-pack-origin.md) | Versions stay numbered; each workflow version records what changed in its interface, and versions record their pack | Accepted |
| [115](0115-knowledge-templates.md) | Knowledge templates are keyed starting points, shipped in packs and followed by AI drafts | Accepted |
| [116](0116-git-sync.md) | Git sync commits what's published to a repository; Git stays the way in through CI | Accepted |
| [117](0117-huxley-agent.md) | An optional Huxley agent, which a server compromise alone can't use to run code | Accepted (amended by 123, extended by 138) |
| [118](0118-integrations-are-registry-packs.md) | Integrations are registry packs, not built into the binary | Accepted |
| [119](0119-first-run-setup-wizard.md) | A first-run setup wizard for the first owner | Accepted |
| [120](0120-post-quantum-cryptography.md) | Post-quantum cryptography | Accepted (amended by 123) |
| [121](0121-system-email-in-the-database.md) | System email is set up in the database | Accepted |
| [122](0122-drafts-for-forms-scripts-and-snippets.md) | Forms, scripts and snippets have drafts, like workflows | Accepted |
| [123](0123-agent-before-1-0-and-its-cryptography.md) | The Huxley agent is built before 1.0, with CNSA 2.0 suites and hybrid approvals | Accepted |
| [124](0124-local-sign-ins-require-mfa.md) | Local sign-ins require MFA; staff use passkeys | Accepted |
| [125](0125-completion-handlers.md) | Workflow completion handlers: on success, on cancel and always | Accepted |
| [126](0126-checking-for-new-releases.md) | Checking for new releases | Accepted |
| [127](0127-engine-projects.md) | Engine projects group engine items beside their folders | Accepted |
| [128](0128-easier-pagination.md) | Easier pagination: more styles, detection, `paginate` and `each_page` | Accepted |
| [129](0129-integration-events.md) | Integration events: vendor callbacks on a connection's URL | Accepted |
| [130](0130-item-documents.md) | Forms, scripts and snippets as documents like workflows | Accepted |
| [131](0131-development-module.md) | Development: stories, epics and iterations for software teams | Accepted |
| [132](0132-vendors-directory.md) | One vendors directory for purchasing and vendor risk | Accepted |
| [133](0133-report-designer.md) | Reports: designed PDFs from datasets and records | Accepted |
| [134](0134-widgets-and-dashboard-designer.md) | Widgets as library items, a dashboard designer, and widgets on other pages | Accepted |
| [135](0135-announcements.md) | Announcements: notifications staff send to staff and to clients | Accepted |
| [136](0136-document-signing.md) | Document signing: envelopes, signers, sealed PDFs | Accepted |
| [137](0137-mcp-call-step.md) | Calling external MCP servers from workflows (`mcp.call`) | Accepted |
| [138](0138-agent-relays.md) | Agent relays: a CONNECT forwarder on an enrolled agent, TLS end to end | Accepted |
| [140](0140-ai-provider-integrations.md) | AI providers are integrations; models chosen per step, by variable, or in Settings | Accepted |
| [141](0141-mcp-client-oauth-sessions-resources.md) | MCP servers: OAuth discovery and client registration, reused sessions, resources and prompts | Accepted |
| [142](0142-storage-integrations.md) | Storage buckets and blobs: storage integrations and `storage.*` steps | Accepted |
| [143](0143-external-databases.md) | External databases (SQL, NoSQL, Redis) are integrations; steps bind values as parameters | Accepted |
| [144](0144-impersonation.md) | Impersonating staff and client contacts | Accepted |
| [145](0145-system-backups.md) | Built-in system backups: encrypted with age, uploaded to a storage integration | Accepted |
| [146](0146-marketing-campaigns.md) | Marketing: campaigns, audiences, consent and campaign email | Accepted |
| [147](0147-storefront.md) | A portal storefront whose requests become opportunities | Accepted |
| [148](0148-secret-links.md) | Secret links: one-time links for passwords, encrypted in the browser | Accepted |
| [151](0151-database-steps-through-agents.md) | Database steps through a Huxley Agent: signed TCP tunnels, drivers stay in the engine | Proposed |
| [155](0155-database-server-identity.md) | Database connections signing in as the Huxley server's own AWS role or Azure managed identity, for organizations the operator lists | Accepted |
| [157](0157-marketing-bounce-matching-and-mailer.md) | Marketing email: bounce reports matched to sends by VERP and Message-ID, its own mailer, and a DNS check | Accepted |
| [158](0158-network-discovery.md) | Network discovery through Huxley Agents: a separate scan process, signed scan jobs, classification and matching on the server, and a review queue | Accepted |
| [159](0159-graphql-integrations.md) | GraphQL APIs are integrations; `graphql.request` names one, and the editor browses its schema | Accepted |
| [160](0160-access-map-blast-radius.md) | The access map: SaaS connections and endpoint agents as a graph, scored, with hub analysis, compromise simulation and privilege-escalation paths | Accepted |
| [161](0161-access-map-identity-providers.md) | The access map reads identity providers: Entra ID enterprise apps and Google Workspace OAuth grants, through the organization's connections | Accepted |
| [162](0162-graphql-apis-through-agents.md) | GraphQL API connections through Huxley Agent tunnels (`via`), over https unless opted out; one tunnel audit event for every kind | Accepted |

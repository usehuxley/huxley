//! The permission registry: every permission Huxley checks, in one place.
//!
//! Feature modules add their permissions here as they arrive. A role holding
//! `*` has every permission, including ones added later.

use serde::Serialize;
use utoipa::ToSchema;

/// Where a permission is evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PermissionScope {
    /// Checked against a specific organization (and inherited grants above it).
    Org,
    /// Instance-wide: checked against the root organization.
    Instance,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    pub key: &'static str,
    pub description: &'static str,
    pub scope: PermissionScope,
}

macro_rules! permissions {
    ($( $ident:ident = $key:literal, $scope:ident, $desc:literal; )*) => {
        $( pub const $ident: &str = $key; )*
        /// Every permission, in display order.
        pub const ALL: &[Permission] = &[
            $( Permission { key: $key, description: $desc, scope: PermissionScope::$scope }, )*
        ];
    };
}

permissions! {
    ORG_READ = "org:read", Org, "View organizations";
    ORG_CREATE = "org:create", Org, "Create sub-organizations";
    ORG_UPDATE = "org:update", Org, "Rename organizations";
    ORG_MOVE = "org:move", Org, "Move organizations within the tree";
    ORG_ARCHIVE = "org:archive", Org, "Archive organizations";
    ORG_SETTINGS_MANAGE = "org:settings:manage", Org, "Change organization settings, such as branding and numbering, and lock them for sub-organizations";
    USER_READ = "user:read", Instance, "View users";
    USER_CREATE = "user:create", Instance, "Create users";
    USER_UPDATE = "user:update", Instance, "Edit users and enable or disable them";
    USER_IMPERSONATE = "user:impersonate", Org, "Sign in as a staff member to see what they see, with your passkey and a reason (recorded in the audit log). Only people whose roles are all where you hold this, and who hold nothing you don't";
    PORTAL_IMPERSONATE = "portal:impersonate", Org, "Open the client portal as one of a client's contacts, read-only, with your passkey and a reason (recorded in the audit log)";
    IMPERSONATION_MANAGE = "impersonation:manage", Instance, "See everyone's active impersonations and force them to end";
    ROLE_READ = "role:read", Instance, "View roles";
    ROLE_MANAGE = "role:manage", Instance, "Create, edit, and delete custom roles";
    ROLE_ASSIGN = "role_assignment:manage", Org, "Grant and remove roles at an organization";
    AUDIT_READ = "audit:read", Org, "View the audit log: everything, held at the root; an organization's own events (and those below it), held there";
    MODULES_MANAGE = "platform:modules:manage", Instance, "Turn feature modules on or off";
    CUSTOM_FIELD_MANAGE = "custom_field:manage", Instance, "Define custom fields";
    TAG_MANAGE = "tag:manage", Instance, "Create, rename, and delete tags";
    TEAM_MANAGE = "team:manage", Instance, "Create teams and manage their members";
    NOTIFICATION_SEND = "notification:send", Org, "Send announcements: to staff, held at the top; to client contacts in the portal, held at their organizations";
    SERVICE_ACCOUNT_MANAGE = "service_account:manage", Instance, "Create service accounts and manage their API tokens";
    SECURITY_POLICY_MANAGE = "security:policy:manage", Instance, "Set sign-in security policy, such as requiring two-factor authentication";
    WORKFLOW_READ = "workflow:read", Org, "View workflows and their runs";
    WORKFLOW_WRITE = "workflow:write", Org, "Create and edit workflow drafts, and test-run them";
    WORKFLOW_PUBLISH = "workflow:publish", Org, "Publish and archive workflows";
    WORKFLOW_RUN = "workflow:run", Org, "Start and cancel runs of published workflows";
    RUNNERS_MANAGE = "platform:runners:manage", Instance, "Enrol, register and revoke script runners";
    DATASETS_SQL = "platform:datasets:sql", Instance, "Run read-only SQL over every organization's dataset rows";
    JOBS_MANAGE = "platform:jobs:manage", Instance, "See workflow jobs that failed repeatedly and retry them";
    EMAIL_MANAGE = "platform:email:manage", Instance, "Set up how Huxley sends its own email (SMTP or Microsoft Graph) and send test messages";
    UPDATES_MANAGE = "platform:updates:manage", Instance, "See which Huxley version is running and check for new releases";
    RETENTION_MANAGE = "platform:retention:manage", Instance, "Set how long workflow runs, events, notifications and AI call records are kept";
    BACKUP_MANAGE = "platform:backup:manage", Instance, "Set up built-in system backups (where they go, the public keys they're encrypted to, the schedule), run one now and see their history";
    AUDIT_STREAM_MANAGE = "platform:audit_streams:manage", Instance, "Stream the audit log to a SIEM, and change or remove the streams";
    FILE_SCAN_MANAGE = "platform:file_scans:manage", Instance, "See uploads the malware scan quarantined or couldn't check, and scan them again or delete them";
    INTEGRATION_READ = "integration:read", Org, "View integrations and their actions";
    INTEGRATION_MANAGE = "integration:manage", Org, "Import integrations from OpenAPI specs and update them";
    CONNECTION_READ = "connection:read", Org, "View connections (never their secrets)";
    CONNECTION_MANAGE = "connection:manage", Org, "Create connections and change their credentials";
    FORM_SUBMIT = "form:submit", Org, "Fill in forms, which starts their workflows";
    FORM_MANAGE = "form:manage", Org, "Create and change forms";
    SCRIPT_READ = "script:read", Org, "View scripts in the library";
    SCRIPT_MANAGE = "script:manage", Org, "Add scripts to the library and change them";
    SNIPPET_READ = "snippet:read", Org, "View snippets (reusable text for workflows)";
    SNIPPET_MANAGE = "snippet:manage", Org, "Add snippets and change them";
    REPORT_READ = "report:read", Org, "View reports and report blocks, and render reports (with each data source's own permission)";
    REPORT_MANAGE = "report:manage", Org, "Add, change, publish and delete reports and report blocks, and choose the reports record PDFs use";
    ENGINE_PROJECT_READ = "engine_project:read", Org, "View engine projects (groups of workflows, forms, scripts, snippets and datasets)";
    ENGINE_PROJECT_MANAGE = "engine_project:manage", Org, "Create, change and archive engine projects, and add items to them or take items out (with the items' own permission to change them)";
    PACK_INSTALL = "pack:install", Org, "Install, upgrade and export packs";
    GIT_SYNC_MANAGE = "git_sync:manage", Org, "Connect an organization to a Git repository, where what it publishes is committed";
    DATASET_READ = "dataset:read", Org, "View datasets and their rows";
    DATASET_MANAGE = "dataset:manage", Org, "Create and change datasets, and write their rows";
    AI_MANAGE = "ai:manage", Org, "Set up the AI provider (with its key and budget) and see AI usage";
    AI_USE = "ai:use", Org, "Use the AI assistant (it acts with your own permissions)";
    VARIABLE_MANAGE = "variable:manage", Org, "Set organization variables and secrets for workflows, and lock them for sub-organizations";
    CRM_READ = "crm:read", Org, "View company details, contacts and sites";
    CRM_MANAGE = "crm:manage", Org, "Create and change contacts and sites, and edit company details";
    CRM_CONFIGURE = "crm:configure", Instance, "Keep the list of roles people hold on clients' account teams, and set up maps: the tile server and site address lookup";
    TICKET_READ = "ticket:read", Org, "View tickets, their notes and activity";
    TICKET_WRITE = "ticket:write", Org, "Create and work tickets: change them, add notes, change status, assign";
    TICKET_ESCALATE = "ticket:escalate", Org, "Escalate tickets to the next support tier, and approve or decline others' escalation requests (without it, people who work tickets ask for escalation)";
    PROJECT_READ = "project:read", Org, "View projects, their phases, milestones, tasks and budget";
    PROJECT_WRITE = "project:write", Org, "Work projects: add tasks and mark milestones reached";
    PROJECT_MANAGE = "project:manage", Org, "Create and change projects, their budgets and templates";
    SERVICEDESK_CONFIGURE = "servicedesk:configure", Instance, "Set up service queues, support tiers, SLA policies and mailboxes";
    MAILBOX_INGEST = "mailbox:ingest", Instance, "Post email to service desk mailboxes (for a mail server's forwarding)";
    WORKFORCE_READ = "workforce:read", Instance, "See people's skills, certifications and availability";
    TIME_OFF_REASON_READ = "time_off_reason:read", Instance, "See why people are away: the kind of time off (e.g. sick) and its notes. People see their own, and workforce managers everyone's";
    WORKFORCE_MANAGE = "workforce:manage", Instance, "Keep the skills and certifications catalogs, verify skills, and set what work requires";
    KB_READ = "kb:read", Org, "Read published knowledge base articles";
    KB_WRITE = "kb:write", Org, "Write knowledge base articles and submit them for review";
    KB_PUBLISH = "kb:publish", Org, "Approve, reject, publish and archive knowledge base articles, and keep their categories";
    VAULT_READ = "vault:read", Org, "See credential vault items (never their secrets) and who revealed them";
    VAULT_REVEAL = "vault:reveal", Org, "Reveal credential vault secrets (each reveal is logged and audited)";
    ASSET_READ = "asset:read", Org, "View assets, their relationships and impact";
    ASSET_WRITE = "asset:write", Org, "Add, change, relate and delete assets";
    AGENT_READ = "agent:read", Org, "See Huxley Agent devices and enrolment tokens";
    AGENT_MANAGE = "agent:manage", Org, "Create enrolment tokens, and approve and revoke Huxley Agent devices";
    AGENT_RUN = "agent:run", Org, "Run approved scripts on Huxley Agent devices, and see their results";
    AGENT_APPROVE = "agent:approve", Org, "Approve script versions to run on Huxley Agent devices, signing each approval with your passkey";
    CMDB_CONFIGURE = "cmdb:configure", Instance, "Keep asset types and their fields";
    DISCOVERY_READ = "discovery:read", Org, "See the devices network discovery found, and its scans and profiles";
    DISCOVERY_REVIEW = "discovery:review", Org, "Approve, merge and ignore devices network discovery found";
    DISCOVERY_MANAGE = "discovery:manage", Org, "Set up network discovery: profiles, collectors, a client's opt-in, and scanning now";
    VAULT_MANAGE = "vault:manage", Org, "Add, change and delete credential vault items and their secrets";
    SECRET_LINK_CREATE = "secret_link:create", Org, "Make secret links (one-time links for a password or file) for an organization, and see and expire your own";
    SECRET_LINK_MANAGE = "secret_link:manage", Org, "See, expire and delete everyone's secret links at an organization";
    SECRET_LINK_CONFIGURE = "secret_link:configure", Instance, "Set secret links' defaults and limits";
    CATALOG_READ = "catalog:read", Org, "View the product catalog: products, services and bundles";
    CATALOG_MANAGE = "catalog:manage", Org, "Add, change and retire products, services and bundles, with their costs and prices";
    COST_READ = "cost:read", Org, "See costs and margins: product costs, quote and order line costs, quote margins, estimate costs, purchase and stock costs";
    AGREEMENT_READ = "agreement:read", Org, "View agreements: what they cover, their rates and lines, and how time falls under them";
    AGREEMENT_MANAGE = "agreement:manage", Org, "Add, change and cancel agreements, their coverage, rates and lines";
    DASHBOARD_READ = "dashboard:read", Org, "View dashboards and keep personal ones";
    DASHBOARD_MANAGE = "dashboard:manage", Org, "Add, change and delete shared dashboards";
    LINK_READ = "link:read", Org, "See links on Home";
    LINK_MANAGE = "link:manage", Org, "Add, change and delete links";
    DEV_READ = "dev:read", Org, "View development stories, epics and iterations";
    DEV_WRITE = "dev:write", Org, "Create and work development stories and epics, and plan iterations";
    DEV_CONFIGURE = "dev:configure", Instance, "Set up development: workflow states, labels and Git sources";
    TIMESHEET_SUBMIT = "timesheet:submit", Instance, "Submit your own timesheets";
    TIMESHEET_APPROVE = "timesheet:approve", Instance, "Approve, reject and reopen the timesheets of people in teams you lead";
    SALES_READ = "sales:read", Org, "View leads, opportunities and the pipeline";
    SALES_WRITE = "sales:write", Org, "Capture and work leads, convert them, and create, change and move opportunities";
    SALES_CONFIGURE = "sales:configure", Instance, "Keep the pipeline's stages, the win and loss reasons, and the quote review rules";
    SALES_OVERRIDE = "sales:review:override", Org, "Send a quote that needs review without an approved review (it's recorded)";
    MARKETING_READ = "marketing:read", Org, "View marketing campaigns, their members and results, and lists";
    MARKETING_MANAGE = "marketing:manage", Org, "Create and change campaigns and lists, add members, record responses and contacts' consent, and send campaign email";
    MARKETING_CONFIGURE = "marketing:configure", Instance, "Set up marketing: the consent mode, sending rate, tracking and email footer";
    SIGN_READ = "sign:read", Org, "View documents sent for signature, their audit trails and signed copies";
    SIGN_SEND = "sign:send", Org, "Send documents for signature, and remind, void and copy them";
    SIGN_TEMPLATE_WRITE = "sign:template:write", Org, "Create, change and delete signing templates";
    SIGN_CONFIGURE = "sign:configure", Instance, "Set up signing: the sealing certificate, timestamping and defaults";
    INVENTORY_READ = "inventory:read", Org, "View stock, locations, serial numbers and movements";
    INVENTORY_WRITE = "inventory:write", Org, "Receive, move, adjust and return stock, and allocate parts to tickets and projects";
    INVENTORY_CONFIGURE = "inventory:configure", Org, "Keep locations (warehouses, bins, vehicles), which products are stocked, and reorder points";
    VENDOR_READ = "vendor:read", Org, "View the vendors directory and which clients use each vendor";
    VENDOR_MANAGE = "vendor:manage", Org, "Keep the vendors directory and mark which clients use each vendor";
    PROCUREMENT_READ = "procurement:read", Org, "View purchase orders";
    PROCUREMENT_WRITE = "procurement:write", Org, "Draft and submit purchase orders, mark them ordered, and receive deliveries";
    PROCUREMENT_APPROVE = "procurement:approve", Org, "Approve or send back purchase orders over the approval threshold, and set the threshold";
    BILLING_READ = "billing:read", Org, "View invoices, billing runs and what's still unbilled";
    BILLING_WRITE = "billing:write", Org, "Run billing, edit, hold and void draft invoices, and make credit memos";
    BILLING_APPROVE = "billing:approve", Org, "Approve invoices for sending and syncing";
    BILLING_CONFIGURE = "billing:configure", Org, "Keep billing settings (the default hourly rate, currency and payment terms) and, at the top, the invoice review rules";
    BILLING_OVERRIDE = "billing:review:override", Org, "Approve an invoice that needs review without an approved review (it's recorded)";
    EXPENSE_WRITE = "expense:write", Org, "Log your own expenses and mileage, with receipts, against tickets, projects and clients";
    EXPENSE_READ = "expense:read", Org, "View everyone's expenses";
    EXPENSE_APPROVE = "expense:approve", Org, "Approve and reject expense reports";
    EXPENSE_CONFIGURE = "expense:configure", Instance, "Keep expense categories, limits and mileage rates";
    GRC_READ = "grc:read", Org, "View compliance frameworks, controls and programs";
    GRC_ASSESS = "grc:assess", Org, "Record how controls are implemented, keep evidence, and run assessments";
    GRC_MANAGE = "grc:manage", Instance, "Import compliance frameworks and keep the control set and its mappings";
    RISK_MANAGE = "risk:manage", Org, "Keep the risk register: risks, scores and treatments, and asking clients to accept risks";
    ADVISORY_READ = "advisory:read", Org, "View client profiles, alignment with standards, and advisory plans";
    ADVISORY_ADVISE = "advisory:advise", Org, "Run alignment and business reviews, and keep recommendations, roadmaps and budgets";
    ADVISORY_MANAGE = "advisory:manage", Instance, "Keep the standards library, service tiers and review templates";
}

/// Wildcard granting every permission.
pub const WILDCARD: &str = "*";

/// The registry entry for a permission key.
pub fn get(key: &str) -> Option<&'static Permission> {
    ALL.iter().find(|p| p.key == key)
}

/// Whether a permission key is registered (or the wildcard).
pub fn is_known(key: &str) -> bool {
    key == WILDCARD || ALL.iter().any(|p| p.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_well_formed() {
        let mut keys: Vec<_> = ALL.iter().map(|p| p.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), ALL.len(), "duplicate permission key");
        assert!(ALL.iter().all(|p| p.key.contains(':')));
        assert!(is_known(ORG_READ) && is_known(WILDCARD) && !is_known("org:explode"));
    }
}

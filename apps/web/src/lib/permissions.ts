/** Permission keys the UI uses to decide what to show. The API enforces them. */
export const SETTINGS_SECTIONS = [
	{ key: 'organizations', label: 'Organizations', permission: 'org:read', group: 'Organization' },
	{ key: 'users', label: 'Users', permission: 'user:read', group: 'Organization' },
	{ key: 'teams', label: 'Teams', permission: 'user:read', group: 'Organization' },
	{ key: 'roles', label: 'Roles', permission: 'role:read', group: 'Organization' },
	{
		key: 'service-accounts',
		label: 'Service Accounts',
		permission: 'service_account:manage',
		group: 'Organization'
	},
	{
		key: 'fields',
		label: 'Fields',
		permission: 'custom_field:manage',
		group: 'Organization'
	},
	{ key: 'tags', label: 'Tags', permission: 'tag:manage', group: 'Organization' },
	{
		key: 'home',
		label: 'Home Dashboards',
		permission: 'dashboard:manage',
		group: 'Organization'
	},
	{ key: 'sso', label: 'Single Sign-On', permission: 'security:policy:manage', group: 'Security' },
	{ key: 'audit', label: 'Audit Log', permission: 'audit:read', group: 'Security' },
	{
		key: 'impersonation',
		label: 'Impersonation',
		// Any of these (ADR-144): impersonate staff, open the portal as a
		// contact, or see and end everyone's impersonations.
		permission: ['user:impersonate', 'portal:impersonate', 'impersonation:manage'],
		group: 'Security'
	},
	{
		key: 'audit-streams',
		label: 'Audit Streaming',
		permission: 'platform:audit_streams:manage',
		group: 'Security'
	},
	{
		key: 'secret-links',
		label: 'Secret Links',
		permission: 'secret_link:configure',
		module: 'secret_links',
		group: 'Security'
	},
	{
		key: 'file-scans',
		label: 'Malware Scanning',
		permission: 'platform:file_scans:manage',
		group: 'Security'
	},
	{
		key: 'retention',
		label: 'Data Retention',
		permission: 'platform:retention:manage',
		group: 'Security'
	},
	{
		key: 'backups',
		label: 'Backups',
		permission: 'platform:backup:manage',
		group: 'Security'
	},
	{
		key: 'account-team-roles',
		label: 'Account Team Roles',
		permission: 'crm:configure',
		module: 'crm',
		group: 'Clients'
	},
	{
		key: 'maps',
		label: 'Maps',
		permission: 'crm:configure',
		module: 'crm',
		group: 'Clients'
	},
	{
		key: 'queues',
		label: 'Service Queues',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'tiers',
		label: 'Support Tiers',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'sla',
		label: 'SLA Policies',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'triage',
		label: 'AI Triage',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'work-types',
		label: 'Work Types',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'responses',
		label: 'Canned Responses',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'mailboxes',
		label: 'Mailboxes',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'ticket-type-requirements',
		label: 'Ticket Type Requirements',
		permission: 'workforce:manage',
		module: ['workforce', 'servicedesk'],
		group: 'Service desk'
	},
	{
		key: 'development',
		label: 'Development',
		permission: 'dev:configure',
		module: 'development',
		group: 'Development'
	},
	{
		key: 'calendars',
		label: 'Calendars',
		permission: 'workforce:manage',
		module: 'workforce',
		group: 'Workforce'
	},
	{
		key: 'timesheets',
		label: 'Timesheets',
		permission: 'workforce:manage',
		module: 'workforce',
		group: 'Workforce'
	},
	{
		key: 'asset-sync',
		label: 'Asset Sync',
		permission: 'cmdb:configure',
		module: 'cmdb',
		group: 'Assets'
	},
	{
		key: 'sales',
		label: 'Sales Pipeline',
		permission: 'sales:configure',
		module: 'sales',
		group: 'Business'
	},
	{
		key: 'marketing',
		label: 'Marketing',
		permission: 'marketing:configure',
		module: 'marketing',
		group: 'Business'
	},
	{
		key: 'inventory',
		label: 'Inventory',
		permission: 'inventory:configure',
		module: 'inventory',
		group: 'Business'
	},
	{
		key: 'billing',
		label: 'Billing',
		permission: 'billing:configure',
		module: 'billing',
		group: 'Business'
	},
	{
		key: 'expenses',
		label: 'Mileage Rates',
		permission: 'expense:configure',
		module: 'expenses',
		group: 'Business'
	},
	{
		key: 'signing',
		label: 'Signing',
		permission: 'sign:configure',
		module: 'signing',
		group: 'Business'
	},
	{
		key: 'status',
		label: 'Platform Status',
		permission: 'platform:modules:manage',
		group: 'Platform'
	},
	{ key: 'modules', label: 'Modules', permission: 'platform:modules:manage', group: 'Platform' },
	{ key: 'email', label: 'Email', permission: 'platform:email:manage', group: 'Platform' },
	{ key: 'updates', label: 'Updates', permission: 'platform:updates:manage', group: 'Platform' },
	{ key: 'ai', label: 'AI', permission: 'ai:manage', group: 'Platform' },
	{ key: 'packs', label: 'Packs', permission: 'pack:install', group: 'Platform' },
	{ key: 'git-sync', label: 'Git Sync', permission: 'git_sync:manage', group: 'Platform' },
	{
		key: 'runners',
		label: 'Script Runners',
		permission: 'platform:runners:manage',
		group: 'Platform'
	},
	{ key: 'agents', label: 'Huxley Agent', permission: 'agent:read', group: 'Platform' },
	{ key: 'jobs', label: 'Workflow Jobs', permission: 'platform:jobs:manage', group: 'Platform' }
] as const;

export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];

/** The groups of the Settings menu, in order. */
export const SETTINGS_GROUPS = [
	'Organization',
	'Security',
	'Clients',
	'Service desk',
	'Development',
	'Workforce',
	'Assets',
	'Business',
	'Platform'
] as const;

/**
 * Sections the user may see: those whose permission (any of them, for a
 * list) they hold, and a module's sections only while it's on (all of
 * them, for a list).
 */
export function visibleSections(
	granted: readonly string[],
	modules: readonly string[] = []
): SettingsSection[] {
	return SETTINGS_SECTIONS.filter(
		(s) =>
			[s.permission].flat().some((p) => granted.includes(p)) &&
			(!('module' in s) || [s.module].flat().every((m) => modules.includes(m)))
	);
}

/** The Settings menu: the visible sections in their groups, empty groups left out. */
export function settingsMenu(
	granted: readonly string[],
	modules: readonly string[] = []
): { label: string; items: { href: string; label: string }[] }[] {
	const sections = visibleSections(granted, modules);
	return SETTINGS_GROUPS.map((group) => ({
		label: group,
		items: sections
			.filter((s) => s.group === group)
			.map((s) => ({ href: `/settings/${s.key}`, label: s.label }))
	})).filter((g) => g.items.length > 0);
}

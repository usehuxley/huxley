/** Permission keys the UI uses to decide what to show. The API enforces them. */
export const SETTINGS_SECTIONS = [
	{ key: 'organizations', label: 'Organizations', permission: 'org:read', group: 'Organization' },
	{ key: 'users', label: 'Users', permission: 'user:read', group: 'Organization' },
	{ key: 'teams', label: 'Teams', permission: 'user:read', group: 'Organization' },
	{ key: 'roles', label: 'Roles', permission: 'role:read', group: 'Organization' },
	{
		key: 'service-accounts',
		label: 'Service accounts',
		permission: 'service_account:manage',
		group: 'Organization'
	},
	{
		key: 'fields',
		label: 'Fields & tags',
		permission: 'custom_field:manage',
		group: 'Organization'
	},
	{ key: 'security', label: 'Security', permission: 'security:policy:manage', group: 'Security' },
	{ key: 'sso', label: 'Single sign-on', permission: 'security:policy:manage', group: 'Security' },
	{ key: 'audit', label: 'Audit log', permission: 'audit:read', group: 'Security' },
	{
		key: 'audit-streams',
		label: 'Audit streaming',
		permission: 'platform:audit_streams:manage',
		group: 'Security'
	},
	{
		key: 'file-scans',
		label: 'Malware scanning',
		permission: 'platform:file_scans:manage',
		group: 'Security'
	},
	{
		key: 'retention',
		label: 'Data retention',
		permission: 'platform:retention:manage',
		group: 'Security'
	},
	{
		key: 'queues',
		label: 'Service queues',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'sla',
		label: 'SLA policies',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'triage',
		label: 'AI triage',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'work-types',
		label: 'Work types',
		permission: 'servicedesk:configure',
		module: 'servicedesk',
		group: 'Service desk'
	},
	{
		key: 'responses',
		label: 'Canned responses',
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
		key: 'skills',
		label: 'Skills & certifications',
		permission: 'workforce:manage',
		module: 'workforce',
		group: 'Workforce'
	},
	{
		key: 'calendars',
		label: 'Calendars',
		permission: 'workforce:manage',
		module: 'workforce',
		group: 'Workforce'
	},
	{
		key: 'asset-types',
		label: 'Asset types',
		permission: 'cmdb:configure',
		module: 'cmdb',
		group: 'Assets'
	},
	{
		key: 'asset-sync',
		label: 'Asset sync',
		permission: 'cmdb:configure',
		module: 'cmdb',
		group: 'Assets'
	},
	{
		key: 'sales',
		label: 'Sales pipeline',
		permission: 'sales:configure',
		module: 'sales',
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
		label: 'Expenses',
		permission: 'expense:configure',
		module: 'expenses',
		group: 'Business'
	},
	{ key: 'modules', label: 'Modules', permission: 'platform:modules:manage', group: 'Platform' },
	{ key: 'email', label: 'Email', permission: 'platform:email:manage', group: 'Platform' },
	{ key: 'updates', label: 'Updates', permission: 'platform:email:manage', group: 'Platform' },
	{ key: 'ai', label: 'AI', permission: 'ai:manage', group: 'Platform' },
	{ key: 'packs', label: 'Packs', permission: 'pack:install', group: 'Platform' },
	{ key: 'git-sync', label: 'Git sync', permission: 'git_sync:manage', group: 'Platform' },
	{
		key: 'runners',
		label: 'Script runners',
		permission: 'platform:runners:manage',
		group: 'Platform'
	},
	{ key: 'agents', label: 'Huxley agent', permission: 'agent:read', group: 'Platform' },
	{ key: 'jobs', label: 'Workflow jobs', permission: 'platform:jobs:manage', group: 'Platform' }
] as const;

export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];

/** The groups of the Settings menu, in order. */
export const SETTINGS_GROUPS = [
	'Organization',
	'Security',
	'Service desk',
	'Workforce',
	'Assets',
	'Business',
	'Platform'
] as const;

/** Sections the user may see; a module's sections only while it's on. */
export function visibleSections(
	granted: readonly string[],
	modules: readonly string[] = []
): SettingsSection[] {
	return SETTINGS_SECTIONS.filter(
		(s) => granted.includes(s.permission) && (!('module' in s) || modules.includes(s.module))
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

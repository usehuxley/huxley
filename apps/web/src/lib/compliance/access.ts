// The access map (ADR-160): option lists and labels for its attributes.
import type { BadgeTone } from '@usehuxley/ui';
import type { components } from '@usehuxley/api-client';

export type AccessNode = components['schemas']['AccessNode'];
export type AccessEdge = components['schemas']['AccessEdge'];
export type PathStep = components['schemas']['AccessPathStep'];
export type NodeName = components['schemas']['AccessNodeName'];

type Option = { value: string; label: string };

export const NODE_KINDS: Option[] = [
	{ value: 'connection', label: 'Connection' },
	{ value: 'app', label: 'App' },
	{ value: 'identity', label: 'Identity' },
	{ value: 'agent', label: 'Agent' },
	{ value: 'tenant', label: 'Tenant' },
	{ value: 'system', label: 'System' },
	{ value: 'data_store', label: 'Data Store' },
	{ value: 'role', label: 'Role' },
	{ value: 'group', label: 'Group' }
];

export const AUTH_MECHANISMS: Option[] = [
	{ value: 'oauth_delegated', label: 'OAuth (delegated)' },
	{ value: 'oauth_app_only', label: 'OAuth (app-only)' },
	{ value: 'api_key', label: 'API key' },
	{ value: 'basic', label: 'Basic auth' },
	{ value: 'bearer_token', label: 'Bearer token' },
	{ value: 'service_account', label: 'Service account' },
	{ value: 'saml_app', label: 'SAML enterprise app' },
	{ value: 'oidc_app', label: 'OIDC enterprise app' },
	{ value: 'agent_certificate', label: 'Agent certificate' },
	{ value: 'certificate', label: 'Certificate' },
	{ value: 'ssh_key', label: 'SSH key' },
	{ value: 'password', label: 'Password' },
	{ value: 'none', label: 'None' },
	{ value: 'unknown', label: 'Unknown' }
];

export const PRIVILEGES: Option[] = [
	{ value: 'none', label: 'None' },
	{ value: 'read', label: 'Read' },
	{ value: 'write', label: 'Write' },
	{ value: 'admin', label: 'Admin' },
	{ value: 'owner', label: 'Owner' }
];

export const TENANCIES: Option[] = [
	{ value: 'single_client', label: 'Single client' },
	{ value: 'multi_tenant', label: 'Multi-tenant' },
	{ value: 'msp_wide', label: 'MSP-wide' }
];

export const STORAGES: Option[] = [
	{ value: 'huxley_vault', label: 'Huxley vault' },
	{ value: 'huxley_connection', label: 'Huxley connection' },
	{ value: 'vendor', label: 'Vendor' },
	{ value: 'local_device', label: 'Local device' },
	{ value: 'hardware_backed', label: 'Hardware-backed' },
	{ value: 'none', label: 'None' },
	{ value: 'unknown', label: 'Unknown' }
];

export const MFAS: Option[] = [
	{ value: 'enforced', label: 'Enforced' },
	{ value: 'conditional_access', label: 'Conditional access' },
	{ value: 'not_enforced', label: 'Not enforced' },
	{ value: 'not_applicable', label: 'Not applicable' },
	{ value: 'unknown', label: 'Unknown' }
];

export const CLASSIFICATIONS: Option[] = [
	{ value: 'none', label: 'None' },
	{ value: 'public', label: 'Public' },
	{ value: 'internal', label: 'Internal' },
	{ value: 'confidential', label: 'Confidential' },
	{ value: 'restricted', label: 'Restricted' }
];

export const CRITICALITIES: Option[] = [
	{ value: 'low', label: 'Low' },
	{ value: 'medium', label: 'Medium' },
	{ value: 'high', label: 'High' },
	{ value: 'critical', label: 'Critical' }
];

export const EDGE_KINDS: Option[] = [
	{ value: 'can_act_as', label: 'Can act as' },
	{ value: 'has_scope_on', label: 'Has scope on' },
	{ value: 'stores_credential_for', label: 'Stores credential for' },
	{ value: 'runs_on', label: 'Runs on' },
	{ value: 'federates', label: 'Federates sign-in to' }
];

export const SOURCES: Record<string, string> = {
	manual: 'Added by hand',
	huxley: 'Huxley',
	connection: 'Connection',
	agent_device: 'Agent device',
	vendor: 'Vendor risk',
	asset: 'Asset',
	integration: 'Integration',
	device: 'Agent device',
	entra: 'Entra ID',
	google_workspace: 'Google Workspace'
};

/** An identity provider's credential: names and dates only. */
export type ProviderCredential = {
	kind: string;
	name: string | null;
	on: string;
	startsOn: string | null;
	expiresOn: string | null;
};

/** What an identity provider said about a node (`providerDetails`), for its page. */
export type ProviderFacts = {
	provider: 'entra' | 'google_workspace';
	/** An app (not the tenant itself). */
	app: boolean;
	facts: [string, string][];
	permissions: { kind: 'application' | 'delegated'; name: string }[];
	owners: { name: string | null; principal: string | null }[];
	credentials: ProviderCredential[];
	signIns: { last: string | null; delegated: string | null; appOnly: string | null } | null;
};

const str = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null);
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const strings = (v: unknown): string[] => list(v).filter((x): x is string => typeof x === 'string');

export function providerFacts(d: Record<string, unknown>): ProviderFacts {
	const provider = d.provider === 'google_workspace' ? 'google_workspace' : 'entra';
	const facts: [string, string][] = [];
	const add = (label: string, v: unknown) => {
		if (typeof v === 'string' && v !== '') facts.push([label, v]);
		else if (typeof v === 'number') facts.push([label, String(v)]);
		else if (typeof v === 'boolean') facts.push([label, v ? 'Yes' : 'No']);
	};
	if (provider === 'entra') {
		add('Tenant ID', d.tenantId);
		add('Domain', d.domain);
		add('Application (client) ID', d.appId);
		add('Object ID', d.objectId);
		add('Publisher', d.publisher);
		add('Microsoft first-party', d.firstParty);
		add('Single sign-on', d.singleSignOn);
		if (d.appId !== undefined) {
			add('Admin consent', d.adminConsent);
			add('Users who consented', d.consentedUsers);
		}
	} else {
		add('Domain', d.domain);
		add('OAuth client ID', d.clientId);
		add('Users with a token', d.users);
		if (d.domainWideDelegation === true) {
			add('Domain-wide delegation', true);
			add('Authorized', str(d.authorizedAt)?.slice(0, 10));
		}
		const some = strings(d.someUsers);
		if (some.length > 0) add('Some of them', some.join(', '));
		const apis = strings(d.usedApis);
		if (apis.length > 0) add('APIs used recently', apis.join(', '));
		add('User ID', d.userId);
		add('Group ID', d.groupId);
		add('Email', d.email);
		add('Super admin', d.superAdmin);
		add('Delegated admin', d.delegatedAdmin);
		add('Enrolled in 2-step verification', d.enrolledIn2Sv);
		add('2-step verification enforced', d.enforcedIn2Sv);
		add('Added by hand', d.addedByHand);
	}
	// Identities (sc-415): users, groups and admin roles.
	add('Sign-in name', d.principal);
	add('User type', d.userType);
	add('MFA registered', d.mfaRegistered);
	add('Role ID', d.roleId);
	add('Built-in role', d.builtIn);
	const roles = strings(d.roles);
	if (roles.length > 0) add('Admin roles', roles.join(', '));
	const scoped = strings(d.scopedRoles);
	if (scoped.length > 0) add('Roles over part of the tenant', scoped.join(', '));
	const permissions = [
		...strings(d.applicationPermissions).map((name) => ({ kind: 'application' as const, name })),
		...strings(d.delegatedPermissions).map((name) => ({ kind: 'delegated' as const, name }))
	];
	const owners = list(d.owners).map((o) => {
		const r = (o ?? {}) as Record<string, unknown>;
		return { name: str(r.name), principal: str(r.principal) };
	});
	const credentials = list(d.credentials).map((c) => {
		const r = (c ?? {}) as Record<string, unknown>;
		return {
			kind: str(r.kind) ?? 'secret',
			name: str(r.name),
			on: str(r.on) ?? 'enterprise_app',
			startsOn: str(r.startsOn),
			expiresOn: str(r.expiresOn)
		};
	});
	const s = d.signIns as Record<string, unknown> | null | undefined;
	const signIns =
		s && typeof s === 'object'
			? { last: str(s.last), delegated: str(s.delegated), appOnly: str(s.appOnly) }
			: null;
	const app = d.appId !== undefined || d.clientId !== undefined;
	return { provider, app, facts, permissions, owners, credentials, signIns };
}

export const GAINED: Record<string, string> = {
	control: 'Controlled',
	write: 'Write access',
	read: 'Read access'
};

/** The option's label, or `—` when unset. */
export function named(list: Option[], value: string | null | undefined) {
	if (!value) return '—';
	return list.find((o) => o.value === value)?.label ?? value;
}

/** A score band's badge tone. */
export function bandTone(band: string): BadgeTone {
	return band === 'critical'
		? 'danger'
		: band === 'high'
			? 'warning'
			: band === 'medium'
				? 'info'
				: 'neutral';
}

export function bandLabel(band: string) {
	return band.charAt(0).toUpperCase() + band.slice(1);
}

export function gainedTone(g: string): BadgeTone {
	return g === 'control' ? 'danger' : g === 'write' ? 'warning' : 'info';
}

/** "Option a" lists to a `<Select>` with an empty choice first. */
export function withBlank(list: Option[], blank = 'Not recorded'): Option[] {
	return [{ value: '', label: blank }, ...list];
}

/** One scope a line (or comma-separated) into a list. */
export function scopeList(text: string) {
	return text
		.split(/[\n,]/)
		.map((s) => s.trim())
		.filter(Boolean);
}

/** A path as node names: `A → B → C`. */
export function pathNames(steps: PathStep[], names: Map<string, string>) {
	if (steps.length === 0) return [];
	return [steps[0].from, ...steps.map((s) => s.to)].map((id) => names.get(id) ?? 'Unknown');
}

/** Rounds an impact to one decimal place. */
export const impact = (n: number) => (Math.round(n * 10) / 10).toString();

const COLUMN = 280;
const ROW = 80;

/**
 * A compromise laid out left to right: the compromised nodes in the first
 * column, each reached node in the column of its depth, stacked and
 * centred; and each step of the paths once.
 */
export function layoutCompromise(
	compromised: string[],
	reached: { nodeId: string; gained: string; depth: number; path: PathStep[] }[]
) {
	const column = new Map<string, number>(compromised.map((id) => [id, 0]));
	const gained = new Map<string, string>();
	for (const r of reached) {
		column.set(r.nodeId, r.depth);
		gained.set(r.nodeId, r.gained);
	}
	const columns = new Map<number, string[]>();
	for (const [id, c] of column) columns.set(c, [...(columns.get(c) ?? []), id]);
	const position = new Map<string, { x: number; y: number }>();
	for (const [c, ids] of columns)
		ids.forEach((id, i) =>
			position.set(id, { x: c * COLUMN, y: (i - (ids.length - 1) / 2) * ROW })
		);
	const steps = new Map<string, PathStep & { id: string }>();
	for (const r of reached)
		for (const s of r.path) {
			const id = `${s.edgeId}-${s.reverse}`;
			if (!steps.has(id)) steps.set(id, { ...s, id });
		}
	return {
		nodes: [...column.keys()].map((id) => ({
			id,
			position: position.get(id) ?? { x: 0, y: 0 },
			gained: gained.get(id)
		})),
		steps: [...steps.values()]
	};
}

/** Most nodes the whole-map graph draws: the highest-scoring first. */
export const GRAPH_LIMIT = 150;

export type MapNode = Pick<AccessNode, 'id' | 'name' | 'kind' | 'status' | 'score'>;
export type MapEdge = Pick<
	AccessEdge,
	'id' | 'fromNode' | 'toNode' | 'kind' | 'privilege' | 'score'
>;

/**
 * A whole map laid out left to right: at most `limit` nodes (the first
 * given, which come highest score first), each in the column of its
 * distance from a node nothing reaches (or, in a cycle, from the
 * highest-scoring one), stacked by score; and the edges between them.
 */
export function layoutMap(nodes: MapNode[], edges: MapEdge[], limit = GRAPH_LIMIT) {
	const kept = nodes.slice(0, limit);
	const ids = new Set(kept.map((n) => n.id));
	const shown = edges.filter((e) => ids.has(e.fromNode) && ids.has(e.toNode));
	const out = new Map<string, string[]>();
	const reached = new Set<string>();
	for (const e of shown) {
		out.set(e.fromNode, [...(out.get(e.fromNode) ?? []), e.toNode]);
		reached.add(e.toNode);
	}
	const column = new Map<string, number>();
	const walk = (start: string) => {
		column.set(start, 0);
		const queue = [start];
		while (queue.length > 0) {
			const at = queue.shift() as string;
			const c = column.get(at) ?? 0;
			for (const to of out.get(at) ?? [])
				if (!column.has(to)) {
					column.set(to, c + 1);
					queue.push(to);
				}
		}
	};
	for (const n of kept) if (!reached.has(n.id) && !column.has(n.id)) walk(n.id);
	for (const n of kept) if (!column.has(n.id)) walk(n.id);
	const columns = new Map<number, string[]>();
	for (const n of kept) {
		const c = column.get(n.id) ?? 0;
		columns.set(c, [...(columns.get(c) ?? []), n.id]);
	}
	const position = new Map<string, { x: number; y: number }>();
	for (const [c, list] of columns)
		list.forEach((id, i) =>
			position.set(id, { x: c * COLUMN, y: (i - (list.length - 1) / 2) * ROW })
		);
	return {
		nodes: kept.map((n) => ({ node: n, position: position.get(n.id) ?? { x: 0, y: 0 } })),
		edges: shown,
		hidden: nodes.length - kept.length
	};
}

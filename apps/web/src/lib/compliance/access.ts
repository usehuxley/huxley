// The access map (ADR-160): option lists and labels for its attributes.
import type { BadgeTone } from '@usehuxley/ui';
import type { components } from '@usehuxley/api-client';

export type AccessNode = components['schemas']['AccessNode'];
export type AccessEdge = components['schemas']['AccessEdge'];
export type Activation = components['schemas']['AccessActivation'];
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
	/** A user's interactive and non-interactive sign-ins (Entra ID, sc-422). */
	userSignIns: { interactive: string | null; nonInteractive: string | null } | null;
};

/** An edge's label on the graph: its kind, its privilege, and whether it
 * is only eligible (a PIM-eligible role, sc-422), what activating it
 * takes, and whether it's stale (sc-429). */
export function edgeLabel(e: MapEdge) {
	const p = e.privilege ? ` · ${named(PRIVILEGES, e.privilege).toLowerCase()}` : '';
	const needs = e.eligible ? activationShort(e.activation) : null;
	const eligible = e.eligible ? ` · eligible${needs ? ` (${needs})` : ''}` : '';
	return `${named(EDGE_KINDS, e.kind).toLowerCase()}${p}${eligible}${e.stale ? ' · stale' : ''}`;
}

/** What activating an eligible edge takes, in a few words: approval,
 * MFA, or nothing known (sc-429). */
export function activationShort(a: Activation | null | undefined): string | null {
	if (!a) return null;
	if (a.approval) return 'needs approval';
	if (a.mfa || a.authContext) return 'needs MFA';
	return null;
}

/** Everything activating an eligible edge takes (sc-429), for its node's
 * edge list. */
export function activationText(a: Activation | null | undefined): string | null {
	if (!a) return null;
	const parts: string[] = [];
	if (a.approval) parts.push('approval');
	if (a.mfa) parts.push('MFA');
	if (a.authContext) parts.push(`authentication context ${a.authContext}`);
	if (a.justification) parts.push('a justification');
	if (a.ticketing) parts.push('a ticket number');
	const needs = parts.length > 0 ? `needs ${listed(parts)}` : 'needs nothing more';
	const hours = duration(a.maxDuration);
	return hours ? `${needs}; up to ${hours}` : needs;
}

function listed(parts: string[]) {
	return parts.length < 2
		? parts.join('')
		: `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`;
}

/** An ISO 8601 duration such as `PT8H` or `PT30M`, in words. */
function duration(d: string | null | undefined): string | null {
	const m = d ? /^P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?)?$/.exec(d) : null;
	if (!m || (!m[1] && !m[2] && !m[3])) return null;
	const out: string[] = [];
	const unit = (n: string | undefined, one: string) => {
		if (n && Number(n) > 0) out.push(`${Number(n)} ${one}${Number(n) === 1 ? '' : 's'}`);
	};
	unit(m[1], 'day');
	unit(m[2], 'hour');
	unit(m[3], 'minute');
	return out.length > 0 ? out.join(' ') : null;
}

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
		// Graph refused PIM for want of a licence (sc-435).
		add('Licence needed', d.licenceNeeded);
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
	// PIM-eligible (sc-422): the user may activate them. Those kept from the
	// last sync because eligibility couldn't be read just now are marked
	// (sc-435).
	const marked = (names: string[], stale: unknown) => {
		const old = new Set(strings(stale));
		return names.map((n) => (old.has(n) ? `${n} (stale)` : n)).join(', ');
	};
	const eligible = strings(d.eligibleRoles);
	if (eligible.length > 0) add('Eligible admin roles', marked(eligible, d.staleEligibleRoles));
	// PIM for Groups (sc-429): memberships or ownerships the user may activate.
	const groups = strings(d.eligibleGroups);
	if (groups.length > 0) add('Eligible groups', marked(groups, d.staleEligibleGroups));
	// A group's app roles on apps (sc-435).
	const appRoles = strings(d.appRoles);
	if (appRoles.length > 0) add('App roles', appRoles.join(', '));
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
	const u = d.userSignIns as Record<string, unknown> | null | undefined;
	const userSignIns =
		u && typeof u === 'object'
			? { interactive: str(u.interactive), nonInteractive: str(u.nonInteractive) }
			: null;
	const app = d.appId !== undefined || d.clientId !== undefined;
	return { provider, app, facts, permissions, owners, credentials, signIns, userSignIns };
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

/** A node on the graph (`AccessNodeCard.svelte`). */
export const NODE_WIDTH = 230;
export const NODE_HEIGHT = 60;
/**
 * Between two columns: room for an edge's label (the longest, "stores
 * credential for · owner", is about 170px) clear of the nodes on both sides.
 */
export const COLUMN_GAP = 210;
const COLUMN = NODE_WIDTH + COLUMN_GAP;
/** Between two nodes of a column: room for two labels' worth of edges. */
const ROW = NODE_HEIGHT + 28;

/**
 * Orders each column's nodes to cut down crossing edges: a few sweeps,
 * left to right then back, each sorting a column by the mean place of its
 * nodes' neighbours in the column before (the barycentre heuristic). Nodes
 * with no neighbour there keep their place; ties keep the given order.
 */
export function orderColumns(columns: Map<number, string[]>, links: [string, string][]) {
	const near = new Map<string, string[]>();
	for (const [a, b] of links) {
		if (a === b) continue;
		near.set(a, [...(near.get(a) ?? []), b]);
		near.set(b, [...(near.get(b) ?? []), a]);
	}
	const keys = [...columns.keys()].sort((a, b) => a - b);
	const place = new Map<string, number>();
	const index = (c: number) => (columns.get(c) ?? []).forEach((id, i) => place.set(id, i));
	keys.forEach(index);
	const column = new Map<string, number>();
	for (const [c, ids] of columns) for (const id of ids) column.set(id, c);
	const sort = (c: number, from: number) => {
		const ids = columns.get(c) ?? [];
		const weight = ids.map((id, i) => {
			const ns = (near.get(id) ?? []).filter((n) => column.get(n) === from);
			return ns.length === 0 ? i : ns.reduce((sum, n) => sum + (place.get(n) ?? 0), 0) / ns.length;
		});
		const sorted = ids
			.map((id, i) => ({ id, i, w: weight[i] }))
			.sort((a, b) => a.w - b.w || a.i - b.i)
			.map((x) => x.id);
		columns.set(c, sorted);
		index(c);
	};
	for (let sweep = 0; sweep < 4; sweep++) {
		for (let k = 1; k < keys.length; k++) sort(keys[k], keys[k - 1]);
		for (let k = keys.length - 2; k >= 0; k--) sort(keys[k], keys[k + 1]);
	}
	return columns;
}

/** Each column's nodes stacked and centred on y = 0. */
function positions(columns: Map<number, string[]>) {
	const position = new Map<string, { x: number; y: number }>();
	for (const [c, ids] of columns)
		ids.forEach((id, i) =>
			position.set(id, { x: c * COLUMN, y: (i - (ids.length - 1) / 2) * ROW })
		);
	return position;
}

/**
 * Where an edge is drawn, given its source's right side and its target's
 * left side (where xyflow puts the handles): a curve through the gap
 * between their columns, with its label at its middle, in that gap and
 * clear of the nodes.
 *
 * An edge to a column further left is drawn the other way round, from its
 * target's right side to its source's left side, with the arrow at the
 * start (`reversed`), so it doesn't loop back across the nodes. `shift`
 * moves both ends up or down, to keep an edge clear of its twin running
 * the other way between the same two nodes.
 */
export function edgeGeometry(
	sx: number,
	sy: number,
	tx: number,
	ty: number,
	shift = 0,
	width = NODE_WIDTH
) {
	let reversed = false;
	if (tx < sx) {
		// To the left (or within the column): swap the ends over.
		[sx, sy, tx, ty] = [tx + width, ty, sx - width, sy];
		reversed = true;
	}
	sy += shift;
	ty += shift;
	const dx = tx - sx;
	if (dx < 40) {
		// Within a column: out of the right sides and back, beside it.
		const out = Math.max(COLUMN_GAP * 0.9, 80);
		const ex = tx + width;
		const x = Math.max(sx, ex) + out;
		return {
			path: `M ${sx} ${sy} C ${x} ${sy} ${x} ${ty} ${ex} ${ty}`,
			labelX: Math.max(sx, ex) + out * 0.75,
			labelY: (sy + ty) / 2,
			reversed
		};
	}
	const bend = dx / 2;
	const path = `M ${sx} ${sy} C ${sx + bend} ${sy} ${tx - bend} ${ty} ${tx} ${ty}`;
	if (dx <= COLUMN_GAP + 40)
		return { path, labelX: (sx + tx) / 2, labelY: (sy + ty) / 2, reversed };
	// Across columns: the middle would sit on a column of nodes, so the
	// label goes in the first gap instead, where the curve crosses it.
	const want = sx + COLUMN_GAP / 2;
	const at = (t: number) => {
		const u = 1 - t;
		return {
			x:
				u * u * u * sx + 3 * u * u * t * (sx + bend) + 3 * u * t * t * (tx - bend) + t * t * t * tx,
			y: (u * u * u + 3 * u * u * t) * sy + (3 * u * t * t + t * t * t) * ty
		};
	};
	let lo = 0;
	let hi = 0.5;
	for (let i = 0; i < 30; i++) {
		const mid = (lo + hi) / 2;
		if (at(mid).x < want) lo = mid;
		else hi = mid;
	}
	const p = at(hi);
	return { path, labelX: p.x, labelY: p.y, reversed };
}

/**
 * How far up or down to draw each edge (`edgeGeometry`'s `shift`): edges
 * between the same two nodes, either way round, spread 22px apart so
 * their lines and labels don't sit on each other.
 */
export function edgeShifts(edges: { id: string; from: string; to: string }[]) {
	const pairs = new Map<string, string[]>();
	for (const e of edges) {
		const key = e.from < e.to ? `${e.from} ${e.to}` : `${e.to} ${e.from}`;
		pairs.set(key, [...(pairs.get(key) ?? []), e.id]);
	}
	const shift = new Map<string, number>();
	for (const ids of pairs.values())
		ids.forEach((id, i) => shift.set(id, (i - (ids.length - 1) / 2) * 22));
	return shift;
}

/**
 * With more edges than this, a graph labels only the edges of the node or
 * edge under the pointer (or every edge, when asked to).
 */
export const LABEL_LIMIT = 30;

/** What a graph's edges are labelled for: the node or edge under the pointer, or all. */
export type GraphFocus = { node: string | null; edge: string | null; all: boolean };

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
	const steps = new Map<string, PathStep & { id: string }>();
	for (const r of reached)
		for (const s of r.path) {
			const id = `${s.edgeId}-${s.reverse}`;
			if (!steps.has(id)) steps.set(id, { ...s, id });
		}
	const position = positions(
		orderColumns(
			columns,
			[...steps.values()].map((s) => [s.from, s.to])
		)
	);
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
> &
	Partial<Pick<AccessEdge, 'eligible' | 'activation' | 'stale'>>;

/**
 * A whole map laid out left to right: at most `limit` nodes (the first
 * given, which come highest score first), each in the column of its
 * distance from a node nothing reaches (or, in a cycle, from the
 * highest-scoring one), stacked by score and then reordered to cross
 * fewer edges (`orderColumns`); and the edges between them.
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
	const position = positions(
		orderColumns(
			columns,
			shown.map((e) => [e.fromNode, e.toNode])
		)
	);
	return {
		nodes: kept.map((n) => ({ node: n, position: position.get(n.id) ?? { x: 0, y: 0 } })),
		edges: shown,
		hidden: nodes.length - kept.length
	};
}

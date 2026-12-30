import { describe, expect, it } from 'vitest';
import {
	COLUMN_GAP,
	NODE_WIDTH,
	activationText,
	edgeGeometry,
	edgeLabel,
	edgeShifts,
	layoutMap,
	orderColumns,
	providerFacts
} from './access';

const score = { value: 0, band: 'low' as const, factors: [] };
const node = (id: string) => ({
	id,
	name: id,
	kind: 'app' as const,
	status: 'active' as const,
	score
});
const edge = (fromNode: string, toNode: string) => ({
	id: `${fromNode}-${toNode}`,
	fromNode,
	toNode,
	kind: 'has_scope_on' as const,
	privilege: null,
	score
});

describe('layoutMap', () => {
	it('puts each node in the column of its distance from a root', () => {
		const laid = layoutMap(
			[node('a'), node('b'), node('c'), node('d')],
			[edge('a', 'b'), edge('b', 'c'), edge('a', 'c')]
		);
		const x = Object.fromEntries(laid.nodes.map((n) => [n.node.id, n.position.x]));
		expect(x.a).toBe(0);
		expect(x.b).toBe(NODE_WIDTH + COLUMN_GAP);
		expect(x.c).toBe(NODE_WIDTH + COLUMN_GAP);
		// Unconnected: a root of its own.
		expect(x.d).toBe(0);
		expect(laid.edges).toHaveLength(3);
		expect(laid.hidden).toBe(0);
	});

	it('lays out cycles and keeps to the limit', () => {
		const laid = layoutMap(
			[node('a'), node('b'), node('c')],
			[edge('a', 'b'), edge('b', 'a'), edge('b', 'c')],
			2
		);
		expect(laid.nodes.map((n) => n.node.id)).toEqual(['a', 'b']);
		expect(laid.nodes[0].position.x).toBe(0);
		expect(laid.nodes[1].position.x).toBe(NODE_WIDTH + COLUMN_GAP);
		// The edge to the node left out isn't drawn.
		expect(laid.edges.map((e) => e.id)).toEqual(['a-b', 'b-a']);
		expect(laid.hidden).toBe(1);
	});
});

describe('providerFacts', () => {
	it("lists an Entra app's facts, permissions, owners and credentials", () => {
		const f = providerFacts({
			provider: 'entra',
			appId: 'app-1',
			publisher: 'Acme',
			adminConsent: true,
			consentedUsers: 0,
			applicationPermissions: ['User.Read.All'],
			delegatedPermissions: ['Mail.Read'],
			owners: [{ name: 'Ada', principal: 'ada@contoso.example' }],
			credentials: [
				{ kind: 'secret', name: 'ci', on: 'app_registration', expiresOn: '2027-03-01' }
			],
			signIns: { last: '2026-12-20T08:00:00Z', delegated: null, appOnly: null }
		});
		expect(f.provider).toBe('entra');
		expect(f.facts).toContainEqual(['Publisher', 'Acme']);
		expect(f.facts).toContainEqual(['Admin consent', 'Yes']);
		expect(f.permissions.map((p) => p.kind)).toEqual(['application', 'delegated']);
		expect(f.owners[0].principal).toBe('ada@contoso.example');
		expect(f.credentials[0]).toMatchObject({ name: 'ci', expiresOn: '2027-03-01', startsOn: null });
		expect(f.signIns?.last).toBe('2026-12-20T08:00:00Z');
	});

	it('lists a Google client and its delegation', () => {
		const f = providerFacts({
			provider: 'google_workspace',
			clientId: '1234',
			domainWideDelegation: true,
			authorizedAt: '2026-11-01T00:00:00Z',
			usedApis: ['calendar']
		});
		expect(f.facts).toEqual([
			['OAuth client ID', '1234'],
			['Domain-wide delegation', 'Yes'],
			['Authorized', '2026-11-01'],
			['APIs used recently', 'calendar']
		]);
		expect(f.signIns).toBeNull();
	});

	it("lists a user's admin roles", () => {
		const f = providerFacts({
			provider: 'entra',
			objectId: 'u-1',
			principal: 'grace@contoso.example',
			mfaRegistered: false,
			roles: ['Global Administrator', 'Helpdesk Administrator'],
			scopedRoles: ['User Administrator (/administrativeUnits/au1)']
		});
		expect(f.app).toBe(false);
		expect(f.facts).toContainEqual(['Sign-in name', 'grace@contoso.example']);
		expect(f.facts).toContainEqual(['MFA registered', 'No']);
		expect(f.facts).toContainEqual(['Admin roles', 'Global Administrator, Helpdesk Administrator']);
		expect(f.facts).toContainEqual([
			'Roles over part of the tenant',
			'User Administrator (/administrativeUnits/au1)'
		]);
		expect(f.userSignIns).toBeNull();
	});

	it("lists a user's eligible roles and sign-ins apart", () => {
		const f = providerFacts({
			provider: 'entra',
			objectId: 'u-2',
			eligibleRoles: ['Global Administrator'],
			userSignIns: { interactive: '2026-12-01T09:00:00Z', nonInteractive: null }
		});
		expect(f.facts).toContainEqual(['Eligible admin roles', 'Global Administrator']);
		expect(f.facts.some(([label]) => label === 'Admin roles')).toBe(false);
		expect(f.userSignIns).toEqual({ interactive: '2026-12-01T09:00:00Z', nonInteractive: null });
	});

	it('marks eligibility kept stale, and lists app roles and a missing licence (sc-435)', () => {
		const f = providerFacts({
			provider: 'entra',
			eligibleRoles: ['Global Administrator', 'Helpdesk Administrator'],
			staleEligibleRoles: ['Global Administrator'],
			eligibleGroups: ['Helpdesk Admins (member)'],
			staleEligibleGroups: ['Helpdesk Admins (member)'],
			appRoles: ['Payroll: Admin']
		});
		expect(f.facts).toContainEqual([
			'Eligible admin roles',
			'Global Administrator (stale), Helpdesk Administrator'
		]);
		expect(f.facts).toContainEqual(['Eligible groups', 'Helpdesk Admins (member) (stale)']);
		expect(f.facts).toContainEqual(['App roles', 'Payroll: Admin']);
		const t = providerFacts({ provider: 'entra', tenantId: 't1', licenceNeeded: 'It needs P2' });
		expect(t.facts).toContainEqual(['Licence needed', 'It needs P2']);
	});
});

describe('edgeLabel', () => {
	it('names the kind and privilege, and marks an eligible edge', () => {
		expect(edgeLabel({ ...edge('a', 'b'), privilege: 'admin' })).toBe('has scope on · admin');
		expect(edgeLabel({ ...edge('u', 'r'), kind: 'can_act_as', eligible: true })).toBe(
			'can act as · eligible'
		);
	});

	it('adds what activating takes, and staleness (sc-429)', () => {
		const a = {
			approval: true,
			mfa: true,
			authContext: null,
			justification: true,
			ticketing: false,
			maxDuration: 'PT8H'
		};
		const e = { ...edge('u', 'r'), kind: 'can_act_as' as const, eligible: true, activation: a };
		expect(edgeLabel(e)).toBe('can act as · eligible (needs approval)');
		expect(edgeLabel({ ...e, activation: { ...a, approval: false }, stale: true })).toBe(
			'can act as · eligible (needs MFA) · stale'
		);
		expect(activationText(a)).toBe('needs approval, MFA and a justification; up to 8 hours');
		expect(
			activationText({
				...a,
				approval: false,
				mfa: false,
				justification: false,
				maxDuration: 'PT1H30M'
			})
		).toBe('needs nothing more; up to 1 hour 30 minutes');
		expect(activationText(null)).toBeNull();
	});
});

describe('orderColumns', () => {
	it('reorders a column to uncross its edges', () => {
		const columns = new Map([
			[0, ['a', 'b']],
			[1, ['y', 'x']]
		]);
		orderColumns(columns, [
			['a', 'x'],
			['b', 'y']
		]);
		expect(columns.get(0)).toEqual(['a', 'b']);
		expect(columns.get(1)).toEqual(['x', 'y']);
	});

	it('keeps the given order where nothing says otherwise', () => {
		const columns = new Map([[0, ['c', 'a', 'b']]]);
		orderColumns(columns, []);
		expect(columns.get(0)).toEqual(['c', 'a', 'b']);
	});
});

describe('edgeGeometry', () => {
	it('labels an edge between neighbouring columns halfway, in the gap', () => {
		const g = edgeGeometry(NODE_WIDTH, 0, NODE_WIDTH + COLUMN_GAP, 88);
		expect(g.reversed).toBe(false);
		expect(g.labelX).toBe(NODE_WIDTH + COLUMN_GAP / 2);
		expect(g.labelY).toBe(44);
	});

	it('labels an edge that skips columns in the first gap, not on a column', () => {
		const sx = NODE_WIDTH;
		const tx = NODE_WIDTH * 2 + COLUMN_GAP * 2;
		const g = edgeGeometry(sx, 0, tx, 176);
		expect(g.labelX).toBeCloseTo(sx + COLUMN_GAP / 2, 0);
		expect(g.labelY).toBeGreaterThanOrEqual(0);
		expect(g.labelY).toBeLessThan(88);
	});

	it('draws an edge to the left from its target, the arrow at the start', () => {
		// Source in the second column, target in the first.
		const sx = NODE_WIDTH * 2 + COLUMN_GAP;
		const tx = 0;
		const g = edgeGeometry(sx, 0, tx, 0);
		expect(g.reversed).toBe(true);
		expect(g.path.startsWith(`M ${NODE_WIDTH} 0`)).toBe(true);
		expect(g.labelX).toBe(NODE_WIDTH + COLUMN_GAP / 2);
	});

	it('loops an edge within a column out beside it', () => {
		const g = edgeGeometry(NODE_WIDTH, 0, 0, 88);
		expect(g.reversed).toBe(true);
		expect(g.labelX).toBeGreaterThan(NODE_WIDTH + 60);
	});

	it('moves both ends by the shift', () => {
		const g = edgeGeometry(NODE_WIDTH, 0, NODE_WIDTH + COLUMN_GAP, 0, 11);
		expect(g.labelY).toBe(11);
	});
});

describe('edgeShifts', () => {
	it('spreads edges between the same two nodes, either way round', () => {
		const s = edgeShifts([
			{ id: '1', from: 'a', to: 'b' },
			{ id: '2', from: 'b', to: 'a' },
			{ id: '3', from: 'a', to: 'c' }
		]);
		expect(s.get('1')).toBe(-11);
		expect(s.get('2')).toBe(11);
		expect(s.get('3')).toBe(0);
	});
});

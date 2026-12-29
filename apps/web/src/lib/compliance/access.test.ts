import { describe, expect, it } from 'vitest';
import { layoutMap, providerFacts } from './access';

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
		expect(x.b).toBe(280);
		expect(x.c).toBe(280);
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
		expect(laid.nodes[1].position.x).toBe(280);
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
	});
});

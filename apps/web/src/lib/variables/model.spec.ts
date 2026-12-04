import { describe, expect, it } from 'vitest';
import { inTab, missing, rows, short, where, type Overview, type Resolved } from './model.ts';

const org = (id: string, name: string) => ({ id, name });
const v = (key: string, over: Partial<Resolved> = {}): Resolved => ({
	key,
	type: 'string',
	value: 'x',
	description: null,
	source: org('msp', 'MSP'),
	lockedBy: null,
	setHere: false,
	lockedHere: false,
	overrides: null,
	updatedAt: '2026-12-01T00:00:00Z',
	updatedBy: null,
	...over
});

const overview: Overview = {
	orgs: [
		{
			orgId: 'msp',
			orgName: 'MSP',
			parentId: null,
			variables: [
				v('domain', { setHere: true, value: 'msp.example' }),
				v('seats', { setHere: true, lockedHere: true, type: 'number', value: 25 })
			]
		},
		{
			orgId: 'acme',
			orgName: 'Acme',
			parentId: 'msp',
			variables: [
				v('domain', { setHere: true, value: 'acme.example', overrides: org('msp', 'MSP') }),
				v('seats', { type: 'number', value: 25, lockedBy: org('msp', 'MSP') }),
				v('ninja_id', { setHere: true, type: 'number', value: 1042, source: org('acme', 'Acme') })
			]
		}
	],
	usage: [
		{ namespace: 'vars', key: 'domain', workflows: [{ id: 'w1', name: 'Onboard', orgId: 'msp' }] },
		{ namespace: 'secrets', key: 'api_key', workflows: [{ id: 'w2', name: 'Sync', orgId: 'msp' }] }
	]
};

describe('variables page model', () => {
	const list = rows(overview);
	const row = (key: string) => list.find((r) => r.key === key)!;

	it('lists what is in effect, what is set below, and what workflows read', () => {
		expect(list.map((r) => r.key)).toEqual(['domain', 'ninja_id', 'seats', 'api_key']);
		expect(row('ninja_id').at).toBeUndefined();
		expect(row('ninja_id').setBelow).toEqual(['acme']);
		expect(row('domain').usedBy.map((w) => w.name)).toEqual(['Onboard']);
		expect(row('api_key')).toMatchObject({ kind: 'secret', namespace: 'secrets' });
	});

	it('sorts out tabs and missing ones', () => {
		expect(missing(row('api_key'))).toBe(true);
		expect(missing(row('ninja_id'))).toBe(false);
		expect(inTab(row('domain'), 'overridden')).toBe(true);
		expect(inTab(row('seats'), 'overridden')).toBe(false);
		expect(inTab(row('api_key'), 'secrets')).toBe(true);
		expect(inTab(row('seats'), 'here')).toBe(true);
	});

	it('says where a value comes from, briefly', () => {
		const acme = overview.orgs[1].variables;
		expect(acme.map(where)).toEqual(['override', 'locked', 'here']);
		expect(where(undefined)).toBe('unset');
		expect(short(v('t', { type: 'secret', value: null }))).toBe('••••••••');
		expect(short(v('b', { type: 'bool', value: false }))).toBe('No');
		expect(short(v('j', { type: 'json', value: ['a'] }))).toBe('["a"]');
	});
});

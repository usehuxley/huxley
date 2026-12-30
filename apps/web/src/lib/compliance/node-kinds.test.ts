import { describe, expect, it } from 'vitest';
import { FALLBACK, NODE_KIND_STYLES, legendKinds, nodeKindStyle } from './node-kinds';
import { NODE_KINDS } from './access';

describe('node kinds', () => {
	it('has a style for every kind the map knows', () => {
		for (const k of NODE_KINDS) expect(NODE_KIND_STYLES[k.value], k.value).toBeDefined();
	});

	it('gives each kind its own icon', () => {
		const icons = Object.values(NODE_KIND_STYLES).map((s) => s.icon);
		expect(new Set(icons).size).toBe(icons.length);
	});

	it('falls back for a kind it does not know', () => {
		expect(nodeKindStyle('admin_role')).toBe(FALLBACK);
		expect(nodeKindStyle(null)).toBe(FALLBACK);
		expect(nodeKindStyle('app')).toBe(NODE_KIND_STYLES.app);
		// sc-415's identity kinds.
		expect(nodeKindStyle('role').label).toBe('Role');
		expect(nodeKindStyle('group').label).toBe('Group');
	});

	it('lists the kinds shown, in order, with Other once', () => {
		const legend = legendKinds(['data_store', 'app', 'weird', 'app', 'odd']);
		expect(legend.map((l) => l.style.label)).toEqual(['App', 'Data Store', 'Other']);
	});
});

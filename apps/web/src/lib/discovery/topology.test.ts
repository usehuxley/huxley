import { describe, expect, it } from 'vitest';
import { COLLAPSE_OVER, layout, type Topology, type TopologyNode } from './topology';

const node = (id: string, typeKey: string, status = 'approved'): TopologyNode => ({
	id,
	deviceId: null,
	assetId: null,
	name: id,
	typeKey,
	typeName: null,
	status,
	ip: null,
	mac: null,
	vendor: null
});

const link = (source: string, target: string, sourcePort?: string, vlan?: number) => ({
	id: `${source}-${target}`,
	source,
	target,
	sourcePort: sourcePort ?? null,
	targetPort: null,
	vlan: vlan ?? null,
	via: 'fdb',
	lastSeen: '2026-12-28T00:00:00Z',
	blocked: source === 'core' && target === 'gw'
});

describe('topology layout', () => {
	const pcs = Array.from({ length: COLLAPSE_OVER + 1 }, (_, i) => node(`pc${i}`, 'workstation'));
	const map: Topology = {
		nodes: [
			node('access', 'switch'),
			node('gw', 'firewall'),
			node('core', 'switch'),
			node('ap', 'access_point'),
			node('mac:00:80:77:00:00:99', 'unknown_device', 'ghost'),
			node('lonely', 'printer'),
			...pcs
		],
		links: [
			link('core', 'gw', 'Gi1/0/1'),
			link('core', 'access', 'Gi1/0/48'),
			link('access', 'core', 'Gi1/0/1'),
			link('access', 'ap', 'Gi1/0/12', 20),
			link('access', 'mac:00:80:77:00:00:99', 'Gi1/0/9'),
			...pcs.map((p, i) => link('access', p.id, `Gi1/0/${20 + i}`))
		],
		sites: [],
		truncated: false,
		blocked: []
	};

	it('puts devices in rows under what they connect to', () => {
		const { nodes, edges, unlinked } = layout(map, new Set(['access']));
		const y = (id: string) => nodes.find((n) => n.id === id)!.y;
		expect(y('gw')).toBeLessThan(y('core'));
		expect(y('core')).toBeLessThan(y('access'));
		expect(y('access')).toBeLessThan(y('ap'));
		// LLDP from both ends is one edge, pointing down.
		const up = edges.filter((e) => e.id === 'access|core');
		expect(up).toHaveLength(1);
		expect([up[0].source, up[0].target]).toEqual(['core', 'access']);
		expect(edges.find((e) => e.target === 'ap')!.label).toBe('Gi1/0/12 · VLAN 20');
		expect(edges.find((e) => e.target.startsWith('mac:'))!.ghost).toBe(true);
		// A pair someone removed from the CMDB is marked.
		expect(edges.find((e) => e.id === 'core|gw')!.blocked).toBe(true);
		expect(edges.find((e) => e.target === 'ap')!.blocked).toBe(false);
		expect(unlinked.map((n) => n.id)).toEqual(['lonely']);
	});

	it('collapses many end devices into a chip until expanded', () => {
		const collapsed = layout(map, new Set());
		const chip = collapsed.nodes.find((n) => n.kind === 'group');
		// The PCs and the ghost: eight end devices on the access switch.
		expect(chip).toMatchObject({ id: 'group:access', count: COLLAPSE_OVER + 2 });
		expect(collapsed.nodes.some((n) => n.id === 'pc0')).toBe(false);
		const open = layout(map, new Set(['access']));
		expect(open.nodes.some((n) => n.kind === 'group')).toBe(false);
		expect(open.nodes.filter((n) => n.id.startsWith('pc'))).toHaveLength(COLLAPSE_OVER + 1);
	});
});

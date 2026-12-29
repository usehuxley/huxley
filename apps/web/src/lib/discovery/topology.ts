import type { components } from '@usehuxley/api-client';

export type Topology = components['schemas']['DiscoveryTopology'];
export type TopologyNode = components['schemas']['DiscoveryTopologyNode'];
export type TopologyLink = components['schemas']['DiscoveryTopologyLink'];
export type RelationshipBlock = components['schemas']['AssetRelationshipBlock'];

export const NODE_WIDTH = 190;
const COLUMN = 220;
const ROW = 130;
/** A device with more end devices than this shows them as one chip. */
export const COLLAPSE_OVER = 6;

/** Rows, top to bottom: the edge of the network, switches, access points, the rest. */
export function tier(typeKey: string): number {
	switch (typeKey) {
		case 'firewall':
		case 'router':
			return 0;
		case 'switch':
			return 1;
		case 'access_point':
			return 2;
		default:
			return 3;
	}
}

/** A box on the map: a device, a MAC no device has yet, or a chip of several. */
export type MapNode =
	| { kind: 'node'; id: string; node: TopologyNode; x: number; y: number }
	| { kind: 'group'; id: string; parent: string; count: number; x: number; y: number };

export type MapEdge = {
	id: string;
	source: string;
	target: string;
	label: string;
	ghost: boolean;
	/** Someone removed its CMDB relationship: discovery leaves it out. */
	blocked: boolean;
};

/** What a link's label says: the ports at each end, and its VLAN. */
export function linkLabel(links: TopologyLink[]): string {
	const l = links[0];
	const ports = [l.sourcePort, l.targetPort].filter(Boolean).join(' ↔ ');
	const vlan = links.map((x) => x.vlan).find((v) => v != null);
	return [ports, vlan != null ? `VLAN ${vlan}` : ''].filter(Boolean).join(' · ');
}

/**
 * A top-down layout: firewalls and routers, then switches, access points
 * and everything else, each under what it's connected to. A device with
 * more than {@link COLLAPSE_OVER} end devices shows them as a chip until
 * it's in `expanded`. Devices with no known link aren't on the map: they
 * come back as `unlinked`.
 */
export function layout(topology: Topology, expanded: ReadonlySet<string>) {
	const byId = new Map(topology.nodes.map((n) => [n.id, n]));
	// Each pair once, whichever way round it was seen (LLDP from both ends).
	const pairs = new Map<string, TopologyLink[]>();
	for (const l of topology.links) {
		if (!byId.has(l.source) || !byId.has(l.target)) continue;
		const key = [l.source, l.target].sort().join('|');
		pairs.set(key, [...(pairs.get(key) ?? []), l]);
	}
	const neighbours = new Map<string, Set<string>>();
	for (const links of pairs.values()) {
		const { source, target } = links[0];
		neighbours.set(source, (neighbours.get(source) ?? new Set()).add(target));
		neighbours.set(target, (neighbours.get(target) ?? new Set()).add(source));
	}
	const rank = (id: string) => tier(byId.get(id)!.typeKey);
	// Each device's parent: the neighbour in the row above it (or its own
	// row, for switches below switches) that comes first.
	const linked = topology.nodes.filter((n) => neighbours.has(n.id));
	const order = [...linked].sort(
		(a, b) => tier(a.typeKey) - tier(b.typeKey) || a.name.localeCompare(b.name)
	);
	const parent = new Map<string, string>();
	const placed = new Set<string>();
	// Breadth first from the top, so a switch's parent is the switch nearer
	// the edge.
	for (const root of order) {
		if (placed.has(root.id)) continue;
		placed.add(root.id);
		const queue = [root.id];
		while (queue.length) {
			const id = queue.shift()!;
			const next = [...(neighbours.get(id) ?? [])]
				.filter((n) => !placed.has(n) && rank(n) >= rank(id))
				.sort((a, b) => rank(a) - rank(b) || byId.get(a)!.name.localeCompare(byId.get(b)!.name));
			for (const n of next) {
				placed.add(n);
				parent.set(n, id);
				queue.push(n);
			}
		}
	}
	const children = new Map<string, string[]>();
	for (const [child, p] of parent) children.set(p, [...(children.get(p) ?? []), child]);
	const leaf = (id: string) => rank(id) === 3 && !children.has(id);

	// Rows, in the order of their parents.
	const nodes: MapNode[] = [];
	const shown = new Set<string>();
	const rows: string[][] = [];
	const visit = (id: string, depth: number) => {
		(rows[depth] ??= []).push(id);
		shown.add(id);
		const kids = children.get(id) ?? [];
		const leaves = kids.filter(leaf);
		const collapse = leaves.length > COLLAPSE_OVER && !expanded.has(id);
		for (const kid of kids) {
			if (collapse && leaf(kid)) continue;
			visit(kid, depth + 1);
		}
		if (collapse) {
			(rows[depth + 1] ??= []).push(`group:${id}`);
		}
	};
	for (const root of order.filter((n) => !parent.has(n.id))) visit(root.id, 0);
	rows.forEach((row, depth) => {
		row.forEach((id, i) => {
			const x = (i - (row.length - 1) / 2) * COLUMN;
			const y = depth * ROW;
			if (id.startsWith('group:')) {
				const p = id.slice('group:'.length);
				nodes.push({
					kind: 'group',
					id,
					parent: p,
					count: (children.get(p) ?? []).filter(leaf).length,
					x,
					y
				});
			} else {
				nodes.push({ kind: 'node', id, node: byId.get(id)!, x, y });
			}
		});
	});

	const edges: MapEdge[] = [];
	for (const [key, links] of pairs) {
		const [a, b] = key.split('|');
		if (!shown.has(a) || !shown.has(b)) continue;
		edges.push({
			id: key,
			source: parent.get(b) === a ? a : parent.get(a) === b ? b : links[0].source,
			target: parent.get(b) === a ? b : parent.get(a) === b ? a : links[0].target,
			label: linkLabel(links),
			ghost: byId.get(a)!.status === 'ghost' || byId.get(b)!.status === 'ghost',
			blocked: links.some((l) => l.blocked)
		});
	}
	for (const n of nodes) {
		if (n.kind === 'group') {
			edges.push({
				id: n.id,
				source: n.parent,
				target: n.id,
				label: '',
				ghost: false,
				blocked: false
			});
		}
	}
	const unlinked = topology.nodes.filter((n) => !neighbours.has(n.id));
	return { nodes, edges, unlinked };
}

import { describe, expect, it } from 'vitest';
import { layoutMap } from './access';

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

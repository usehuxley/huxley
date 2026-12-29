<script lang="ts">
	// A compromise drawn left to right (ADR-160): the compromised nodes in
	// the first column, each reached node in the column of its depth, and
	// the steps of the cheapest paths as arrows. Like the asset dependency map.
	// Given `map` instead, the whole map: nodes coloured by their score's
	// band, edges by theirs (`layoutMap`).
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import {
		Background,
		Controls,
		MarkerType,
		Position,
		SvelteFlow,
		type Edge,
		type Node
	} from '@xyflow/svelte';
	import '@xyflow/svelte/dist/style.css';
	import {
		EDGE_KINDS,
		PRIVILEGES,
		layoutCompromise,
		layoutMap,
		named,
		type MapEdge,
		type MapNode,
		type NodeName,
		type PathStep
	} from './access.ts';

	type Reached = { nodeId: string; gained: string; depth: number; path: PathStep[] };
	let {
		compromised = [],
		reached = [],
		names = [],
		map,
		tall = false
	}: {
		compromised?: string[];
		reached?: Reached[];
		names?: NodeName[];
		map?: { nodes: MapNode[]; edges: MapEdge[] };
		tall?: boolean;
	} = $props();

	const WIDTH = 200;
	const byId = $derived(
		new Map<string, { name: string; kind: string }>(
			map ? map.nodes.map((n) => [n.id, n]) : names.map((n) => [n.id, n])
		)
	);
	const kind = (id: string) => byId.get(id)?.kind.replaceAll('_', ' ') ?? '';

	let nodes: Node[] = $state([]);
	let edges: Edge[] = $state([]);
	$effect(() => {
		if (map) {
			const laid = layoutMap(map.nodes, map.edges);
			const labelled = laid.edges.length <= 80;
			nodes = laid.nodes.map(({ node: n, position }) => ({
				id: n.id,
				position,
				data: { label: `${n.name}\n${kind(n.id)} · ${n.score.value}` },
				sourcePosition: Position.Right,
				targetPosition: Position.Left,
				width: WIDTH,
				class: `access-node access-band-${n.score.band}${n.status === 'disabled' ? ' access-disabled' : ''}`,
				ariaLabel: `${n.name}, risk ${n.score.band} ${n.score.value}`
			}));
			edges = laid.edges.map((e) => ({
				id: e.id,
				source: e.fromNode,
				target: e.toNode,
				label: labelled
					? `${named(EDGE_KINDS, e.kind).toLowerCase()}${e.privilege ? ` · ${named(PRIVILEGES, e.privilege).toLowerCase()}` : ''}`
					: undefined,
				class: `access-edge-${e.score.band}`,
				markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--hx-border-strong)' }
			}));
			return;
		}
		const laid = layoutCompromise(compromised, reached);
		nodes = laid.nodes.map(({ id, position, gained }) => ({
			id,
			position,
			data: { label: `${byId.get(id)?.name ?? 'Unknown'}\n${kind(id)}` },
			sourcePosition: Position.Right,
			targetPosition: Position.Left,
			width: WIDTH,
			class: `access-node ${gained ? `access-${gained}` : 'access-compromised'}`,
			ariaLabel: `${byId.get(id)?.name ?? 'Unknown'}, ${gained ?? 'compromised'}`
		}));
		edges = laid.steps.map((s) => ({
			id: s.id,
			source: s.from,
			target: s.to,
			label: s.reverse ? 'hosts' : named(EDGE_KINDS, s.kind).toLowerCase(),
			markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--hx-border-strong)' },
			animated: s.gained === 'control'
		}));
	});
</script>

<div
	class="access-graph {tall
		? 'h-[40rem]'
		: 'h-[28rem]'} w-full overflow-hidden rounded-control border border-border"
	data-testid="access-graph"
>
	<SvelteFlow
		bind:nodes
		bind:edges
		fitView
		minZoom={0.2}
		maxZoom={1.5}
		nodesDraggable={false}
		nodesConnectable={false}
		elementsSelectable={false}
		onnodeclick={({ node }) =>
			void goto(resolve('/(app)/compliance/access-map/[id]', { id: node.id }))}
	>
		<Background />
		<Controls showLock={false} />
	</SvelteFlow>
</div>

<style>
	.access-graph :global(.svelte-flow) {
		--xy-background-color: var(--hx-surface-sunken);
		--xy-background-pattern-color: var(--hx-border);
		--xy-edge-stroke: var(--hx-border-strong);
		--xy-edge-label-background-color: var(--hx-surface);
		--xy-edge-label-color: var(--hx-fg-muted);
		--xy-controls-button-background-color: var(--hx-surface);
		--xy-controls-button-background-color-hover: var(--hx-surface-raised);
		--xy-controls-button-color: var(--hx-fg);
		--xy-controls-button-border-color: var(--hx-border);
		--xy-attribution-background-color: transparent;
	}
	.access-graph :global(.svelte-flow__edge-label) {
		border: 1px solid var(--hx-border);
		border-radius: 9999px;
		padding: 1px 8px;
		font-size: 11px;
		font-weight: 500;
	}
	:global(.access-node) {
		white-space: pre-line;
		font-size: 0.75rem;
		background: var(--color-surface);
		color: var(--color-fg);
		border-color: var(--color-border-strong);
		cursor: pointer;
	}
	:global(.access-compromised) {
		border-color: var(--color-danger);
		border-width: 2px;
		font-weight: 600;
	}
	:global(.access-control) {
		border-color: var(--color-danger);
	}
	:global(.access-write) {
		border-color: var(--color-warning);
	}
	:global(.access-read) {
		border-style: dashed;
	}
	:global(.access-band-critical) {
		border-color: var(--color-danger);
		border-width: 2px;
	}
	:global(.access-band-high) {
		border-color: var(--color-warning);
		border-width: 2px;
	}
	:global(.access-band-medium) {
		border-color: var(--color-info);
	}
	:global(.access-disabled) {
		border-style: dashed;
		opacity: 0.6;
	}
	.access-graph :global(.access-edge-critical .svelte-flow__edge-path) {
		stroke: var(--color-danger);
	}
	.access-graph :global(.access-edge-high .svelte-flow__edge-path) {
		stroke: var(--color-warning);
	}
</style>

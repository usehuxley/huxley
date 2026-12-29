<script lang="ts">
	// A compromise drawn left to right (ADR-160): the compromised nodes in
	// the first column, each reached node in the column of its depth, and
	// the steps of the cheapest paths as arrows. Like the asset dependency map.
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
	import { EDGE_KINDS, layoutCompromise, named, type NodeName, type PathStep } from './access.ts';

	type Reached = { nodeId: string; gained: string; depth: number; path: PathStep[] };
	let {
		compromised,
		reached,
		names
	}: { compromised: string[]; reached: Reached[]; names: NodeName[] } = $props();

	const WIDTH = 200;
	const byId = $derived(new Map(names.map((n) => [n.id, n])));
	const kind = (id: string) => byId.get(id)?.kind.replaceAll('_', ' ') ?? '';

	let nodes: Node[] = $state([]);
	let edges: Edge[] = $state([]);
	$effect(() => {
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
	class="access-graph h-[28rem] w-full overflow-hidden rounded-control border border-border"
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
</style>

<script lang="ts">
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
	import type { components } from '@usehuxley/api-client';
	import { NODE_WIDTH, layout } from './map.ts';

	let { map, centre }: { map: components['schemas']['DependencyMap']; centre: string } = $props();

	const tone = (status: string) =>
		status === 'retired' || status === 'disposed'
			? 'opacity-60'
			: status === 'maintenance'
				? 'border-warning'
				: '';

	let laid = $derived(layout(map, centre));
	let nodes: Node[] = $state([]);
	let edges: Edge[] = $state([]);
	$effect(() => {
		nodes = laid.nodes.map((n) => ({
			id: n.id,
			position: n.position,
			data: { label: `${n.name}\n${n.typeName}` },
			sourcePosition: Position.Right,
			targetPosition: Position.Left,
			width: NODE_WIDTH,
			class: `map-node ${n.id === centre ? 'map-centre' : ''} ${tone(n.status)}`,
			ariaLabel: `${n.name}, ${n.typeName}`
		}));
		edges = laid.arrows.map((a) => ({
			id: a.id,
			source: a.source,
			target: a.target,
			label: a.label,
			// The arrowhead matches the themed edge stroke.
			markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--hx-border-strong)' },
			class: 'map-edge'
		}));
	});
</script>

<div
	class="dependency-map h-[26rem] w-full overflow-hidden rounded-control border border-border"
	data-testid="dependency-map"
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
		onnodeclick={({ node }) => {
			if (node.id !== centre) void goto(resolve('/(app)/assets/[id]', { id: node.id }));
		}}
	>
		<Background />
		<Controls showLock={false} />
	</SvelteFlow>
</div>

<style>
	/* Like the workflow canvas and run graph: the map follows Huxley's theme.
	   xyflow's defaults are light-only, so its edge labels were light text on
	   a white box in dark mode. */
	.dependency-map :global(.svelte-flow) {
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
	.dependency-map :global(.svelte-flow__edge-label) {
		border: 1px solid var(--hx-border);
		border-radius: 9999px;
		padding: 1px 8px;
		font-size: 11px;
		font-weight: 500;
	}
	:global(.map-node) {
		white-space: pre-line;
		font-size: 0.75rem;
		background: var(--color-surface);
		color: var(--color-fg);
		border-color: var(--color-border-strong);
		cursor: pointer;
	}
	:global(.map-centre) {
		border-color: var(--color-accent);
		border-width: 2px;
		font-weight: 600;
		cursor: default;
	}
</style>

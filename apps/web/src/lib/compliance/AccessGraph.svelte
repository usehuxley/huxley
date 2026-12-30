<script lang="ts">
	// A compromise drawn left to right (ADR-160): the compromised nodes in
	// the first column, each reached node in the column of its depth, and
	// the steps of the cheapest paths as arrows. Like the asset dependency map.
	// Given `map` instead, the whole map: nodes framed by their score's
	// band, edges coloured by theirs (`layoutMap`).
	// Each node kind has its own icon and colour (`node-kinds.ts`), listed in
	// the legend below the graph.
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import {
		Background,
		Controls,
		MarkerType,
		SvelteFlow,
		type Edge,
		type Node
	} from '@xyflow/svelte';
	import '@xyflow/svelte/dist/style.css';
	import { Switch } from '@usehuxley/ui';
	import Refit from '#lib/runs/Refit.svelte';
	import AccessEdge from './AccessEdge.svelte';
	import AccessNodeCard from './AccessNodeCard.svelte';
	import {
		EDGE_KINDS,
		GAINED,
		LABEL_LIMIT,
		NODE_HEIGHT,
		NODE_WIDTH,
		bandLabel,
		edgeLabel,
		edgeShifts,
		layoutCompromise,
		layoutMap,
		named,
		type GraphFocus,
		type MapEdge,
		type MapNode,
		type NodeName,
		type PathStep
	} from './access.ts';
	import { legendKinds, nodeKindStyle } from './node-kinds.ts';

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

	const nodeTypes = { access: AccessNodeCard };
	const edgeTypes = { access: AccessEdge };
	const byId = $derived(
		new Map<string, { name: string; kind: string }>(
			map ? map.nodes.map((n) => [n.id, n]) : names.map((n) => [n.id, n])
		)
	);
	const kindOf = (id: string) => byId.get(id)?.kind ?? '';
	const kindName = (id: string) => nodeKindStyle(kindOf(id)).label;
	const BAND_TEXT: Record<string, string> = {
		critical: 'text-danger',
		high: 'text-warning',
		medium: 'text-info'
	};
	const GAINED_TEXT: Record<string, string> = {
		control: 'text-danger',
		write: 'text-warning',
		read: 'text-fg-muted'
	};

	let nodes: Node[] = $state([]);
	let edges: Edge[] = $state([]);
	let showAll = $state(false);
	const focus: GraphFocus = $state({ node: null, edge: null, all: true });
	// Many edges: label only those under the pointer, unless asked for all.
	let many = $derived(edges.length > LABEL_LIMIT);
	$effect(() => {
		focus.all = !many || showAll;
	});
	let width = $state(0);
	let height = $state(0);
	// Fitted here, once the canvas is measured and whenever the nodes change
	// (SvelteFlow's own fitView can run before the canvas has a size).
	let boxes = $derived(
		nodes.map((n) => ({ ...n.position, width: NODE_WIDTH, height: NODE_HEIGHT }))
	);
	let fitKey = $derived(nodes.map((n) => n.id).join(' '));
	let kinds = $derived(legendKinds(nodes.map((n) => String(n.data.kind))));

	const markerEnd = { type: MarkerType.ArrowClosed, color: 'var(--hx-border-strong)' };
	const node = (id: string, position: { x: number; y: number }, data: Record<string, unknown>) => ({
		id,
		type: 'access',
		position,
		data,
		width: NODE_WIDTH,
		height: NODE_HEIGHT
	});

	$effect(() => {
		if (map) {
			const laid = layoutMap(map.nodes, map.edges);
			nodes = laid.nodes.map(({ node: n, position }) => ({
				...node(n.id, position, {
					name: n.name,
					kind: n.kind,
					detail: String(n.score.value),
					detailClass: BAND_TEXT[n.score.band] ?? 'text-fg-muted',
					frame: `access-band-${n.score.band}${n.status === 'disabled' ? ' access-disabled' : ''}`
				}),
				ariaLabel: `${n.name}, ${kindName(n.id)}, risk ${n.score.band} ${n.score.value}`
			}));
			const shift = edgeShifts(
				laid.edges.map((e) => ({ id: e.id, from: e.fromNode, to: e.toNode }))
			);
			edges = laid.edges.map((e) => ({
				id: e.id,
				type: 'access',
				source: e.fromNode,
				target: e.toNode,
				label: edgeLabel(e),
				class: `access-edge-${e.score.band}${e.eligible ? ' access-edge-eligible' : ''}${e.stale ? ' access-edge-stale' : ''}`,
				data: { focus, shift: shift.get(e.id) ?? 0 },
				markerEnd
			}));
			return;
		}
		const laid = layoutCompromise(compromised, reached);
		nodes = laid.nodes.map(({ id, position, gained }) => {
			const name = byId.get(id)?.name ?? 'Unknown';
			return {
				...node(id, position, {
					name,
					kind: kindOf(id),
					detail: gained ? GAINED[gained] : 'Compromised',
					detailClass: gained ? GAINED_TEXT[gained] : 'text-danger',
					frame: gained ? `access-${gained}` : 'access-compromised'
				}),
				ariaLabel: `${name}, ${kindName(id)}, ${gained ? GAINED[gained] : 'compromised'}`
			};
		});
		const shift = edgeShifts(laid.steps.map((s) => ({ id: s.id, from: s.from, to: s.to })));
		edges = laid.steps.map((s) => ({
			id: s.id,
			type: 'access',
			source: s.from,
			target: s.to,
			label: s.reverse ? 'hosts' : named(EDGE_KINDS, s.kind).toLowerCase(),
			class: s.gained === 'control' ? 'access-edge-control' : undefined,
			data: { focus, shift: shift.get(s.id) ?? 0 },
			markerEnd,
			animated: s.gained === 'control'
		}));
	});
</script>

<div
	class="access-graph {tall
		? 'h-[40rem]'
		: 'h-[28rem]'} w-full overflow-hidden rounded-control border border-border"
	data-testid="access-graph"
	bind:clientWidth={width}
	bind:clientHeight={height}
>
	<SvelteFlow
		bind:nodes
		bind:edges
		{nodeTypes}
		{edgeTypes}
		minZoom={0.15}
		maxZoom={1.5}
		nodesDraggable={false}
		nodesConnectable={false}
		elementsSelectable={false}
		onnodeclick={({ node }) =>
			void goto(resolve('/(app)/compliance/access-map/[id]', { id: node.id }))}
		onnodepointerenter={({ node }) => (focus.node = node.id)}
		onnodepointerleave={() => (focus.node = null)}
		onedgepointerenter={({ edge }) => (focus.edge = edge.id)}
		onedgepointerleave={() => (focus.edge = null)}
	>
		<Background />
		<Controls showLock={false} />
		<Refit {width} {height} {boxes} key={fitKey} minZoom={0.15} />
	</SvelteFlow>
</div>
<div
	class="mt-3 flex flex-wrap items-center gap-x-5 gap-y-2 text-xs text-fg-muted"
	data-testid="access-graph-legend"
>
	<ul class="flex flex-wrap items-center gap-x-4 gap-y-2" aria-label="Node kinds">
		{#each kinds as { kind, style } (kind)}
			{@const Icon = style.icon}
			<li class="flex items-center gap-1.5">
				<span class="flex size-5 items-center justify-center rounded {style.tone}">
					<Icon size={12} aria-hidden="true" />
				</span>
				<span class="text-fg">{style.label}</span>
			</li>
		{/each}
	</ul>
	<ul class="flex flex-wrap items-center gap-x-4 gap-y-2" aria-label="Node borders">
		{#if map}
			{#each ['critical', 'high', 'medium'] as band (band)}
				<li class="flex items-center gap-1.5">
					<span class="access-swatch access-card border access-band-{band}" aria-hidden="true"
					></span>
					{bandLabel(band)} risk
				</li>
			{/each}
			<li class="flex items-center gap-1.5">
				<span class="access-swatch access-card access-disabled border" aria-hidden="true"></span>
				Disabled
			</li>
			{#if map.edges.some((e) => e.eligible)}
				<li class="flex items-center gap-1.5">
					<svg class="access-dash" width="20" height="8" aria-hidden="true">
						<line x1="0" y1="4" x2="20" y2="4" />
					</svg>
					Eligible role or group (activated on demand)
				</li>
			{/if}
			{#if map.edges.some((e) => e.stale)}
				<li class="flex items-center gap-1.5">
					<svg class="access-dash access-dash-stale" width="20" height="8" aria-hidden="true">
						<line x1="0" y1="4" x2="20" y2="4" />
					</svg>
					Stale (kept from an earlier sync)
				</li>
			{/if}
		{:else}
			<li class="flex items-center gap-1.5">
				<span class="access-swatch access-card access-compromised border" aria-hidden="true"></span>
				Compromised
			</li>
			{#each ['control', 'write', 'read'] as g (g)}
				<li class="flex items-center gap-1.5">
					<span class="access-swatch access-card border access-{g}" aria-hidden="true"></span>
					{GAINED[g]}
				</li>
			{/each}
		{/if}
	</ul>
	{#if many}
		<label class="ml-auto flex items-center gap-2 text-fg">
			<Switch bind:checked={showAll} />
			Show All Edge Labels
		</label>
		<span class="w-full text-fg-subtle">
			{edges.length} edges: point at a node or an edge to see its labels.
		</span>
	{/if}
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
	/* Labels above the nodes, never under them. */
	.access-graph :global(.svelte-flow__edge-labels) {
		z-index: 1;
	}
	.access-graph :global(.access-edge-label) {
		background: var(--hx-surface);
		color: var(--hx-fg-muted);
		border: 1px solid var(--hx-border);
		border-radius: 9999px;
		padding: 1px 8px;
		font-size: 11px;
		font-weight: 500;
		white-space: nowrap;
		pointer-events: none;
	}
	.access-graph :global(.access-edge-label-lit) {
		color: var(--hx-fg);
		border-color: var(--hx-accent);
	}
	.access-graph :global(.svelte-flow__node-access) {
		cursor: pointer;
	}
	:global(.access-card) {
		border-color: var(--color-border-strong);
	}
	:global(.access-card.access-compromised) {
		border-color: var(--color-danger);
		border-width: 2px;
	}
	:global(.access-card.access-control) {
		border-color: var(--color-danger);
	}
	:global(.access-card.access-write) {
		border-color: var(--color-warning);
	}
	:global(.access-card.access-read) {
		border-style: dashed;
	}
	:global(.access-card.access-band-critical) {
		border-color: var(--color-danger);
		border-width: 2px;
	}
	:global(.access-card.access-band-high) {
		border-color: var(--color-warning);
		border-width: 2px;
	}
	:global(.access-card.access-band-medium) {
		border-color: var(--color-info);
	}
	:global(.access-card.access-disabled) {
		border-style: dashed;
		opacity: 0.6;
	}
	.access-swatch {
		display: inline-block;
		width: 1.25rem;
		height: 0.875rem;
		border-radius: 0.25rem;
		background: var(--hx-surface);
	}
	.access-graph :global(.access-edge-eligible .svelte-flow__edge-path) {
		stroke-dasharray: 6 4;
	}
	.access-graph :global(.access-edge-stale .svelte-flow__edge-path) {
		opacity: 0.45;
	}
	.access-dash-stale {
		opacity: 0.45;
	}
	.access-dash line {
		stroke: var(--hx-border-strong);
		stroke-width: 2;
		stroke-dasharray: 6 4;
	}
	.access-graph :global(.access-edge-critical .svelte-flow__edge-path) {
		stroke: var(--color-danger);
	}
	.access-graph :global(.access-edge-high .svelte-flow__edge-path) {
		stroke: var(--color-warning);
	}
	.access-graph :global(.svelte-flow__edge .access-edge-lit.svelte-flow__edge-path) {
		stroke: var(--hx-accent);
		stroke-width: 2;
	}
</style>

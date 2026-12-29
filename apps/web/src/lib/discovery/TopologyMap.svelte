<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Background, Controls, Position, SvelteFlow, type Edge, type Node } from '@xyflow/svelte';
	import '@xyflow/svelte/dist/style.css';
	import { Network } from '@lucide/svelte';
	import { EmptyState } from '@usehuxley/ui';
	import { NODE_WIDTH, layout, type Topology, type TopologyNode } from './topology.ts';

	let {
		topology,
		ondevice
	}: {
		topology: Topology;
		/** A device that isn't an asset yet was clicked. */
		ondevice: (n: TopologyNode) => void;
	} = $props();

	// Devices whose end devices are shown one by one.
	let expanded = $state(new Set<string>());
	let laid = $derived(layout(topology, expanded));

	const subtitle = (n: TopologyNode) =>
		n.status === 'ghost'
			? (n.vendor ?? 'Not Found Yet')
			: [n.typeName, n.ip].filter(Boolean).join(' · ');

	let nodes: Node[] = $state([]);
	let edges: Edge[] = $state([]);
	$effect(() => {
		nodes = laid.nodes.map((n) =>
			n.kind === 'group'
				? {
						id: n.id,
						position: { x: n.x, y: n.y },
						data: { label: `${n.count} Devices\nShow All` },
						sourcePosition: Position.Bottom,
						targetPosition: Position.Top,
						width: NODE_WIDTH,
						class: 'topo-node topo-group',
						ariaLabel: `${n.count} devices, show all`
					}
				: {
						id: n.id,
						position: { x: n.x, y: n.y },
						data: { label: `${n.node.name}\n${subtitle(n.node)}` },
						sourcePosition: Position.Bottom,
						targetPosition: Position.Top,
						width: NODE_WIDTH,
						class: `topo-node ${n.node.status === 'ghost' ? 'topo-ghost' : ''} ${n.node.status === 'new' ? 'topo-new' : ''}`,

						ariaLabel: `${n.node.name}, ${subtitle(n.node)}`
					}
		);
		edges = laid.edges.map((e) => ({
			id: e.id,
			source: e.source,
			target: e.target,
			label: e.blocked
				? [e.label, 'Not in CMDB'].filter(Boolean).join(' · ')
				: e.label || undefined,
			class: [e.ghost ? 'topo-edge-ghost' : '', e.blocked ? 'topo-edge-blocked' : '']
				.filter(Boolean)
				.join(' ')
		}));
	});

	const open = (id: string) => {
		if (id.startsWith('group:')) {
			expanded = new Set([...expanded, id.slice('group:'.length)]);
			return;
		}
		const n = topology.nodes.find((x) => x.id === id);
		if (n?.assetId) void goto(resolve('/(app)/assets/[id]', { id: n.assetId }));
		else if (n?.deviceId) ondevice(n);
	};
</script>

{#if laid.nodes.length === 0}
	<EmptyState
		title="No Links Yet"
		description="Links show here once a scan reads switches' and routers' neighbour and forwarding tables over SNMP."
	>
		{#snippet icon()}<Network size={20} />{/snippet}
	</EmptyState>
{:else}
	<div
		class="topology-map h-[34rem] w-full overflow-hidden rounded-control border border-border"
		data-testid="topology-map"
	>
		<SvelteFlow
			bind:nodes
			bind:edges
			fitView
			minZoom={0.1}
			maxZoom={1.5}
			nodesDraggable={false}
			nodesConnectable={false}
			elementsSelectable={false}
			onnodeclick={({ node }) => open(node.id)}
		>
			<Background />
			<Controls showLock={false} />
		</SvelteFlow>
	</div>
	<p class="mt-2 text-xs text-fg-subtle">
		From LLDP, CDP, switches' forwarding tables and UniFi and Meraki imports. Dashed boxes are
		devices a switch saw that no scan has found yet. Dotted links are ones someone removed from the
		CMDB.
		{#if topology.truncated}Only the most recently seen devices are shown.{/if}
	</p>
{/if}

{#if laid.unlinked.length > 0}
	<section class="mt-4" aria-label="No Known Link">
		<h3 class="mb-1.5 text-sm font-bold text-fg">No Known Link ({laid.unlinked.length})</h3>
		<ul class="flex flex-wrap gap-1.5 text-xs">
			{#each laid.unlinked as n (n.id)}
				<li>
					<button
						title={subtitle(n)}
						type="button"
						class="rounded-full border border-border px-2.5 py-1 text-fg-muted hover:text-fg"
						onclick={() => open(n.id)}
					>
						{n.name}
					</button>
				</li>
			{/each}
		</ul>
	</section>
{/if}

<style>
	/* Themed like the dependency map. */
	.topology-map :global(.svelte-flow) {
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
	.topology-map :global(.svelte-flow__edge-label) {
		border: 1px solid var(--hx-border);
		border-radius: 9999px;
		padding: 1px 8px;
		font-size: 11px;
		font-weight: 500;
	}
	.topology-map :global(.topo-edge-ghost path) {
		stroke-dasharray: 4 4;
	}
	.topology-map :global(.topo-edge-blocked path) {
		stroke-dasharray: 1 5;
		stroke-linecap: round;
	}
	:global(.topo-node) {
		white-space: pre-line;
		font-size: 0.75rem;
		background: var(--color-surface);
		color: var(--color-fg);
		border-color: var(--color-border-strong);
		cursor: pointer;
	}
	:global(.topo-ghost) {
		border-style: dashed;
		color: var(--color-fg-muted);
		cursor: default;
	}
	:global(.topo-new) {
		border-color: var(--color-warning);
	}
	:global(.topo-group) {
		border-radius: 9999px;
		color: var(--color-fg-muted);
	}
</style>

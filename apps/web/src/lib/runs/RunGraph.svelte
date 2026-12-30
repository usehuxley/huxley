<script lang="ts">
	/**
	 * A run on its workflow, read-only: steps coloured by how they ended,
	 * the path the run took in green up to the step that failed (red). Opens
	 * on the failed step; selecting a step reports it.
	 */
	import {
		Background,
		Controls,
		Panel,
		SvelteFlow,
		type Edge,
		type FitViewOptions,
		type Node
	} from '@xyflow/svelte';
	import { Maximize2, Minimize2 } from '@lucide/svelte';
	import '@xyflow/svelte/dist/style.css';
	import DoubleClickZoom from '#lib/workflows/editor/DoubleClickZoom.svelte';
	import MarkerNode from '#lib/workflows/editor/MarkerNode.svelte';
	import { MARKER, NODE_HEIGHT, NODE_WIDTH, layout } from '#lib/workflows/editor/layout.ts';
	import Refit from './Refit.svelte';
	import RunEdge from './RunEdge.svelte';
	import { graphSize } from './graph-size.svelte.ts';
	import RunStepNode from './RunStepNode.svelte';
	import { edgeStates, stepStates } from './graph.ts';

	let {
		document,
		steps,
		runStatus,
		focus,
		selected,
		onselect,
		height = 380
	}: {
		document: Record<string, unknown>;
		steps: { stepId: string; status: string }[];
		runStatus: string;
		/** The step to open on (the one that failed). */
		focus?: string | null;
		selected?: string | null;
		onselect: (stepId: string) => void;
		/** The canvas's height in pixels, at the normal (smaller) size. */
		height?: number;
	} = $props();
	/** Taller: most of the window, and never shorter than the normal size. */
	let style = $derived(
		graphSize.tall ? `height: max(${height}px, calc(100dvh - 12rem))` : `height: ${height}px`
	);

	const nodeTypes = { step: RunStepNode, marker: MarkerNode };
	const edgeTypes = { run: RunEdge };
	const direction = 'down';

	let placed = $derived(layout(document, null, true, direction));
	let states = $derived(stepStates(steps));
	let edgeState = $derived(edgeStates(placed, states, runStatus));

	function toNodes(): Node[] {
		return placed.nodes.map((n) => {
			const common = {
				id: n.id,
				position: { x: n.x, y: n.y },
				draggable: false,
				connectable: false,
				selectable: false
			};
			if (n.kind === 'step') {
				const id = String(n.step.id);
				return {
					...common,
					type: 'step',
					width: NODE_WIDTH,
					height: NODE_HEIGHT,
					data: {
						step: n.step,
						state: states.get(id),
						selected: selected === id,
						cause: focus === id,
						direction,
						onselect
					}
				};
			}
			const big = n.kind === 'start' || n.kind === 'finish';
			return {
				...common,
				type: 'marker',
				width: big ? NODE_WIDTH : MARKER,
				height: big ? NODE_HEIGHT : MARKER,
				data:
					n.kind === 'start' || n.kind === 'finish'
						? {
								kind: n.kind,
								title: n.title,
								detail: n.detail,
								handler: n.handler,
								direction
							}
						: { kind: n.kind, direction, loop: 'loop' in n && n.loop === true }
			};
		});
	}

	function toEdges(): Edge[] {
		return placed.edges
			.filter((e) => !e.loop)
			.map((e) => ({
				id: e.id,
				source: e.source,
				target: e.target,
				type: 'run',
				selectable: false,
				zIndex: edgeState.get(e.id) === 'none' ? 0 : 1,
				data: { label: e.label, state: edgeState.get(e.id), join: e.join ?? false, direction }
			}));
	}

	let nodes = $state.raw<Node[]>(toNodes());
	let edges = $state.raw<Edge[]>(toEdges());
	$effect(() => {
		nodes = toNodes();
		edges = toEdges();
	});
	// Otherwise on the steps that ran (not the "on failure" section, say).
	let ranNodes = $derived(
		placed.nodes
			.filter((n) => (n.kind === 'step' ? states.has(String(n.step.id)) : n.id === 'start'))
			.map((n) => ({ id: n.id }))
	);
	// Open on the failed step, at full size; otherwise on the whole workflow.
	let focusNode = $derived(
		focus
			? placed.nodes.find((n) => n.kind === 'step' && String(n.step.id) === focus)?.id
			: undefined
	);
	// What to fit again when the canvas changes size: the same as on opening.
	let fitBoxes = $derived(
		placed.nodes
			.filter((n) => (focusNode ? n.id === focusNode : ranNodes.some((r) => r.id === n.id)))
			.map((n) => {
				const big = n.kind === 'step' || n.kind === 'start' || n.kind === 'finish';
				return {
					x: n.x,
					y: n.y,
					width: big ? NODE_WIDTH : MARKER,
					height: big ? NODE_HEIGHT : MARKER
				};
			})
	);
	let canvas = $state<HTMLElement>();
	let canvasWidth = $state(0);
	let canvasHeight = $state(0);
	let fitOptions: FitViewOptions = $derived(
		focusNode
			? { nodes: [{ id: focusNode }], maxZoom: 1, minZoom: 1 }
			: { nodes: ranNodes, maxZoom: 1, minZoom: 0.5, padding: '5%' }
	);
</script>

<div
	bind:this={canvas}
	class="run-graph w-full"
	{style}
	bind:clientWidth={canvasWidth}
	bind:clientHeight={canvasHeight}
	role="group"
	aria-label="Where the run went"
>
	<SvelteFlow
		bind:nodes
		bind:edges
		{nodeTypes}
		{edgeTypes}
		fitView
		fitViewOptions={fitOptions}
		minZoom={0.2}
		maxZoom={1.5}
		nodesDraggable={false}
		nodesConnectable={false}
		elementsSelectable={false}
		nodesFocusable={false}
		edgesFocusable={false}
		panOnScroll
		zoomOnDoubleClick={false}
		proOptions={{ hideAttribution: false }}
	>
		<Background gap={20} />
		<Controls showLock={false} />
		<Panel position="top-right">
			<button
				type="button"
				class="flex items-center gap-1.5 rounded-control border border-border bg-surface px-2.5 py-1.5 text-xs font-medium text-fg-muted shadow-sm hover:text-fg"
				aria-pressed={graphSize.tall}
				onclick={() => (graphSize.tall = !graphSize.tall)}
			>
				{#if graphSize.tall}<Minimize2 size={13} /> Smaller{:else}<Maximize2 size={13} /> Taller{/if}
			</button>
		</Panel>
		<Refit
			width={canvasWidth}
			height={canvasHeight}
			boxes={fitBoxes}
			minZoom={focusNode ? 1 : 0.5}
		/>
		<DoubleClickZoom container={canvas} minZoom={0.2} maxZoom={1.5} />
	</SvelteFlow>
</div>

<style>
	/* Like the editor's canvas: it follows Huxley's theme. */
	.run-graph :global(.svelte-flow) {
		--xy-background-color: var(--hx-surface-sunken);
		--xy-background-pattern-color: var(--hx-border);
		--xy-edge-stroke: var(--hx-border);
		--xy-controls-button-background-color: var(--hx-surface);
		--xy-controls-button-background-color-hover: var(--hx-surface-raised);
		--xy-controls-button-color: var(--hx-fg);
		--xy-controls-button-border-color: var(--hx-border);
		--xy-node-background-color: transparent;
		--xy-node-border: none;
		--xy-node-boxshadow-hover: none;
		--xy-node-boxshadow-selected: none;
		--xy-attribution-background-color: transparent;
		--xy-edge-label-background-color: transparent;
	}
</style>

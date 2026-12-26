<script lang="ts">
	import {
		Background,
		ControlButton,
		Controls,
		MiniMap,
		Panel,
		SvelteFlow,
		type Edge,
		type Node
	} from '@xyflow/svelte';
	import { page } from '$app/state';
	import { ArrowDown, ArrowRight, Map as MapIcon, Plus } from '@lucide/svelte';
	import '@xyflow/svelte/dist/style.css';
	import AddEdge from './AddEdge.svelte';
	import LoopEdge from './LoopEdge.svelte';
	import MarkerNode from './MarkerNode.svelte';
	import DoubleClickZoom from './DoubleClickZoom.svelte';
	import Follow from './Follow.svelte';
	import Opening from './Opening.svelte';
	import StepNode from './StepNode.svelte';
	import {
		HANDLERS,
		MARKER,
		NODE_HEIGHT,
		NODE_WIDTH,
		addHandler,
		layout,
		removableHandler,
		removeHandler,
		shownHandlers,
		type Direction,
		type HandlerKey,
		type Insert
	} from './layout.ts';
	import { pathKey } from './catalog.ts';
	import type { EditorContext } from './context.ts';

	let {
		editor,
		picking,
		onpick
	}: {
		editor: EditorContext;
		/** The "+" whose step picker is open. */
		picking: Insert | null;
		onpick: (insert: Insert) => void;
	} = $props();

	const nodeTypes = { step: StepNode, marker: MarkerNode };
	const edgeTypes = { add: AddEdge, loop: LoopEdge };

	// Top to bottom or left to right: this browser's choice, not part of
	// the workflow.
	const DIRECTION_KEY = 'huxley.canvas.direction';
	function savedDirection(): Direction {
		try {
			return localStorage.getItem(DIRECTION_KEY) === 'right' ? 'right' : 'down';
		} catch {
			return 'down';
		}
	}
	let direction = $state<Direction>(savedDirection());
	function setDirection(next: Direction) {
		direction = next;
		try {
			localStorage.setItem(DIRECTION_KEY, next);
		} catch {
			// Private browsing and the like: the choice lasts for this page.
		}
	}

	// The overview map: shown unless this person hid it (in this browser).
	let userId = $derived((page.data.user as { id?: string } | undefined)?.id ?? '');
	let minimapKey = $derived(`hx-canvas-minimap-hidden:${userId}`);
	function savedMinimap(key: string): boolean {
		try {
			return localStorage.getItem(key) !== '1';
		} catch {
			return true;
		}
	}
	let minimap = $derived(savedMinimap(minimapKey));
	function toggleMinimap() {
		minimap = !minimap;
		try {
			if (minimap) localStorage.removeItem(minimapKey);
			else localStorage.setItem(minimapKey, '1');
		} catch {
			// The choice lasts for this page.
		}
	}

	// Completion handlers the workflow doesn't have yet, to add.
	let addable = $derived.by(() => {
		const shown = shownHandlers(editor.document);
		return HANDLERS.filter((h) => !shown.includes(h.key));
	});
	let adding = $state(false);
	function add(key: HandlerKey) {
		addHandler(editor.document, key);
		editor.changed();
		adding = false;
	}
	function remove(key: HandlerKey) {
		removeHandler(editor.document, key);
		editor.changed();
	}

	let selectedKey = $derived(editor.selected ? pathKey(editor.selected) : null);
	let placed = $derived(layout(editor.document, selectedKey, editor.readonly, direction));

	let width = $state(0);
	let height = $state(0);
	let container = $state<HTMLElement>();
	let selectedAt = $derived.by(() => {
		const node = placed.nodes.find((n) => n.id === selectedKey);
		return node ? { x: node.x, y: node.y } : null;
	});
	// The workflow's extent, for the opening view.
	let bounds = $derived.by(() => {
		const big = (n: (typeof placed.nodes)[number]) =>
			n.kind === 'step' || n.kind === 'start' || n.kind === 'finish';
		return {
			left: Math.min(...placed.nodes.map((n) => n.x)),
			top: Math.min(...placed.nodes.map((n) => n.y)),
			right: Math.max(...placed.nodes.map((n) => n.x + (big(n) ? NODE_WIDTH : MARKER))),
			bottom: Math.max(...placed.nodes.map((n) => n.y + (big(n) ? NODE_HEIGHT : MARKER)))
		};
	});

	const same = (a: Insert | undefined, b: Insert | null) =>
		!!a && !!b && a.index === b.index && a.list.join('.') === b.list.join('.');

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
				return {
					...common,
					type: 'step',
					width: NODE_WIDTH,
					height: NODE_HEIGHT,
					data: { step: n.step, path: n.path, editor, direction }
				};
			}
			const big = n.kind === 'start' || n.kind === 'finish';
			return {
				...common,
				type: 'marker',
				width: big ? NODE_WIDTH : MARKER,
				height: big ? NODE_HEIGHT : MARKER,
				data:
					n.kind === 'start'
						? {
								kind: 'start',
								title: n.title,
								detail: n.detail,
								handler: n.handler,
								onremove:
									n.handler && !editor.readonly && removableHandler(editor.document, n.handler)
										? () => remove(n.handler!)
										: undefined,
								direction,
								// The workflow's start opens its triggers.
								editor: n.id === 'start' ? editor : undefined
							}
						: n.kind === 'finish'
							? { kind: 'finish', title: n.title, detail: n.detail, direction, editor }
							: { kind: n.kind, direction, loop: 'loop' in n && n.loop === true }
			};
		});
	}

	function toEdges(): Edge[] {
		return placed.edges.map((e) => ({
			id: e.id,
			source: e.source,
			target: e.target,
			type: e.loop ? 'loop' : 'add',
			selectable: false,
			data: {
				loop: e.loop,
				label: e.label,
				insert: e.insert,
				active: same(e.insert, picking),
				join: e.join ?? false,
				direction,
				onpick
			}
		}));
	}

	// Filled at once, so the first fit-to-view sees the workflow.
	let nodes = $state.raw<Node[]>(toNodes());
	let edges = $state.raw<Edge[]>(toEdges());
	$effect(() => {
		nodes = toNodes();
		edges = toEdges();
	});
</script>

<div
	bind:this={container}
	bind:clientWidth={width}
	bind:clientHeight={height}
	class="workflow-canvas absolute inset-0 overflow-hidden"
	role="group"
	aria-label="Workflow canvas"
>
	<SvelteFlow
		bind:nodes
		bind:edges
		{nodeTypes}
		{edgeTypes}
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
		<Controls showLock={false}>
			<ControlButton
				class="workflow-canvas-control"
				aria-label={direction === 'down' ? 'Lay Out Left to Right' : 'Lay Out Top to Bottom'}
				title={direction === 'down' ? 'Lay Out Left to Right' : 'Lay Out Top to Bottom'}
				onclick={() => setDirection(direction === 'down' ? 'right' : 'down')}
			>
				{#if direction === 'down'}<ArrowRight size={14} />{:else}<ArrowDown size={14} />{/if}
			</ControlButton>
			<ControlButton
				class="workflow-canvas-control"
				aria-label="Minimap"
				aria-pressed={minimap}
				title={minimap ? 'Hide Minimap' : 'Show Minimap'}
				onclick={toggleMinimap}
			>
				<MapIcon size={14} />
			</ControlButton>
		</Controls>
		{#if minimap}
			<MiniMap pannable zoomable />
		{/if}
		<Opening {width} {height} {bounds} {direction} />
		<Follow selected={selectedAt} {width} {height} {container} {direction} />
		<DoubleClickZoom {container} minZoom={0.2} maxZoom={1.5} />
		{#if !editor.readonly && addable.length > 0}
			<Panel position="top-left">
				<div class="relative">
					<button
						type="button"
						class="flex h-8 items-center gap-1.5 rounded-control border border-border bg-surface px-2.5 text-sm text-fg-muted shadow-sm hover:bg-surface-sunken hover:text-fg"
						aria-expanded={adding}
						aria-controls="add-handler"
						onclick={() => (adding = !adding)}
					>
						<Plus size={14} /> Add Handler
					</button>
					{#if adding}
						<ul
							id="add-handler"
							class="absolute top-9 left-0 z-10 w-64 overflow-hidden rounded-control border border-border bg-surface py-1 shadow-md"
							aria-label="Completion handlers"
						>
							{#each addable as handler (handler.key)}
								<li>
									<button
										type="button"
										class="block w-full px-3 py-1.5 text-left hover:bg-surface-sunken"
										onclick={() => add(handler.key)}
										onkeydown={(e) => {
											if (e.key === 'Escape') adding = false;
										}}
									>
										<span class="block text-sm text-fg">{handler.title}</span>
										<span class="block text-xs text-fg-muted">Runs {handler.detail}</span>
									</button>
								</li>
							{/each}
						</ul>
					{/if}
				</div>
			</Panel>
		{/if}
	</SvelteFlow>
</div>

<style>
	/* The canvas follows Huxley's theme (light, dark, or the OS's). */
	.workflow-canvas :global(.svelte-flow) {
		--xy-background-color: var(--hx-surface-sunken);
		--xy-background-pattern-color: var(--hx-border);
		--xy-edge-stroke: var(--hx-border);
		--xy-controls-button-background-color: var(--hx-surface);
		--xy-controls-button-background-color-hover: var(--hx-surface-raised);
		--xy-controls-button-color: var(--hx-fg);
		--xy-controls-button-border-color: var(--hx-border);
		--xy-minimap-background-color: var(--hx-surface);
		--xy-minimap-mask-background-color: color-mix(
			in srgb,
			var(--hx-surface-sunken) 70%,
			transparent
		);
		--xy-node-background-color: transparent;
		--xy-node-border: none;
		--xy-node-boxshadow-hover: none;
		--xy-node-boxshadow-selected: none;
		--xy-attribution-background-color: transparent;
		--xy-edge-label-background-color: transparent;
	}
	/* A phone has no room for the overview map. */
	@media (max-width: 640px) {
		.workflow-canvas :global(.svelte-flow__minimap) {
			display: none;
		}
	}
	/* Lucide icons are stroked; xyflow's control styles fill svgs. */
	.workflow-canvas :global(.workflow-canvas-control svg) {
		fill: none;
		max-width: 14px;
		max-height: 14px;
	}
	.workflow-canvas :global(.workflow-canvas-control[aria-pressed='true']) {
		color: var(--hx-accent);
	}
	.workflow-canvas :global(.svelte-flow__node) {
		padding: 0;
		border: none;
		background: transparent;
		width: auto;
	}
</style>

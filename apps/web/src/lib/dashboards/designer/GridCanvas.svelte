<!--
	The dashboard designer's canvas (ADR-134): the grid with each cell's live
	result. Drag a cell by its handle to move it, or by its corner to resize
	it; with a cell focused, arrow keys move it and Shift + arrows resize it.
	Cells it lands on move down below it. Click a cell to edit it.
-->
<script lang="ts">
	import { GripVertical, MoveDiagonal2 } from '@lucide/svelte';
	import { TextBlock, Widget, type Answer } from '@usehuxley/widgets';
	import { clamp, GAP, ROW, settle, type Cell, type RenderedCell } from '../grid.ts';
	import Panel from '#lib/home/Panel.svelte';

	let {
		cells = $bindable(),
		selected = $bindable(),
		rendered,
		titleOf,
		readonly = false
	}: {
		cells: Cell[];
		selected: string | null;
		/** The last preview, by cell id. */
		rendered: Record<string, RenderedCell>;
		/** A cell's title, as the page shows it. */
		titleOf: (c: Cell) => string;
		readonly?: boolean;
	} = $props();

	let width = $state(960);
	let stepX = $derived((width - GAP * 11) / 12 + GAP);
	const stepY = ROW + GAP;

	type Drag = {
		id: string;
		mode: 'move' | 'resize';
		startX: number;
		startY: number;
		orig: Cell;
		at: Cell;
	};
	let drag = $state<Drag | null>(null);
	let rows = $derived(
		Math.max(
			8,
			cells.reduce((m, c) => Math.max(m, c.y + c.h), 0) + 4,
			drag ? drag.at.y + drag.at.h + 2 : 0
		)
	);

	function place(c: Cell): Cell {
		return drag?.id === c.id ? drag.at : c;
	}

	function begin(e: PointerEvent, c: Cell, mode: Drag['mode']) {
		if (readonly || e.button !== 0) return;
		e.preventDefault();
		e.stopPropagation();
		(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
		selected = c.id;
		drag = { id: c.id, mode, startX: e.clientX, startY: e.clientY, orig: c, at: c };
	}
	function move(e: PointerEvent) {
		if (!drag) return;
		const dx = Math.round((e.clientX - drag.startX) / stepX);
		const dy = Math.round((e.clientY - drag.startY) / stepY);
		const o = drag.orig;
		drag.at =
			drag.mode === 'move'
				? clamp({ ...o, x: o.x + dx, y: o.y + dy })
				: clamp({ ...o, w: o.w + dx, h: o.h + dy });
	}
	function end() {
		if (!drag) return;
		const done = drag;
		drag = null;
		commit(done.at);
	}
	function commit(next: Cell) {
		cells = settle(
			cells.map((c) => (c.id === next.id ? next : c)),
			next.id
		);
	}

	function onkeydown(e: KeyboardEvent, c: Cell) {
		if (e.key === 'Enter' || e.key === ' ') {
			e.preventDefault();
			selected = c.id;
			return;
		}
		if (readonly) return;
		const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[
			e.key
		];
		if (!d) return;
		e.preventDefault();
		selected = c.id;
		commit(
			e.shiftKey
				? clamp({ ...c, w: c.w + d[0], h: c.h + d[1] })
				: clamp({ ...c, x: c.x + d[0], y: c.y + d[1] })
		);
	}
</script>

<div
	class="relative grid grid-cols-12"
	style="gap: {GAP}px; grid-auto-rows: {ROW}px; grid-template-rows: repeat({rows}, {ROW}px)"
	bind:clientWidth={width}
	role="list"
	aria-label="Dashboard grid"
>
	{#each cells as c (c.id)}
		{@const p = place(c)}
		{@const r = rendered[c.id]}
		{@const title = titleOf(c)}
		<div
			role="listitem"
			class="group relative min-w-0 rounded-card {selected === c.id
				? 'ring-2 ring-accent ring-offset-2 ring-offset-surface-sunken'
				: ''} {drag?.id === c.id ? 'z-10 opacity-90' : ''}"
			style="grid-column: {p.x + 1} / span {p.w}; grid-row: {p.y + 1} / span {p.h}"
		>
			<div
				class="h-full outline-none"
				tabindex="0"
				role="button"
				aria-label="Cell {title}: column {p.x + 1}, row {p.y + 1}, {p.w} wide, {p.h} high"
				aria-pressed={selected === c.id}
				onclick={() => (selected = c.id)}
				onkeydown={(e) => onkeydown(e, c)}
			>
				<div class="pointer-events-none h-full">
					{#if c.panel}
						<Panel panel={c.panel} title={c.title} />
					{:else if c.text}
						<div
							class="h-full rounded-card border border-dashed border-border bg-surface px-4 py-2"
						>
							<TextBlock heading={c.text.heading} body={c.text.body} />
						</div>
					{:else}
						<Widget
							{title}
							viz={(c.inline?.visual.type ?? r?.visual?.type ?? 'table') as never}
							answer={(r?.result?.answer as Answer | null | undefined) ?? null}
							problem={r?.result?.problem ?? null}
							svg={r?.result?.svg ?? null}
							colors={c.inline?.visual.colors ?? r?.visual?.colors}
							format={c.inline?.visual.format ?? r?.visual?.format}
							thresholds={c.inline?.visual.thresholds ?? r?.visual?.thresholds}
							fill
						/>
					{/if}
				</div>
			</div>
			{#if !readonly}
				<button
					type="button"
					class="absolute top-1.5 right-1.5 grid size-7 cursor-grab touch-none place-items-center rounded-control border border-border bg-surface text-fg-subtle opacity-0 shadow-sm group-hover:opacity-100 focus:opacity-100 active:cursor-grabbing {selected ===
					c.id
						? 'opacity-100'
						: ''}"
					aria-label="Move {title}"
					title="Drag to move"
					onpointerdown={(e) => begin(e, c, 'move')}
					onpointermove={move}
					onpointerup={end}
					onpointercancel={end}
				>
					<GripVertical size={14} />
				</button>
				<button
					type="button"
					class="absolute right-0.5 bottom-0.5 grid size-6 cursor-nwse-resize touch-none place-items-center rounded text-fg-subtle opacity-0 group-hover:opacity-100 focus:opacity-100 {selected ===
					c.id
						? 'opacity-100'
						: ''}"
					aria-label="Resize {title}"
					title="Drag to resize"
					onpointerdown={(e) => begin(e, c, 'resize')}
					onpointermove={move}
					onpointerup={end}
					onpointercancel={end}
				>
					<MoveDiagonal2 size={13} />
				</button>
			{/if}
		</div>
	{/each}
</div>

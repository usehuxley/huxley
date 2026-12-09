<script lang="ts">
	/**
	 * Bars over time, one per slot, stacked by series (or a single series).
	 * Hovering a slot shows its counts; a hidden table carries the same
	 * numbers for screen readers.
	 */
	import { slotLabel } from './format.ts';

	export interface Series {
		key: string;
		label: string;
		/** A CSS colour, e.g. `var(--color-success)`. */
		color: string;
	}

	let {
		slots,
		series,
		slotSeconds,
		height = 140,
		label
	}: {
		/** Each slot's start and its value per series key. */
		slots: { at: string; values: Record<string, number> }[];
		series: Series[];
		slotSeconds: number;
		height?: number;
		/** What the chart shows, for its accessible name. */
		label: string;
	} = $props();

	const GAP = 2;
	let width = $state(600);
	let hover = $state<number | null>(null);

	let totals = $derived(slots.map((s) => series.reduce((n, x) => n + (s.values[x.key] ?? 0), 0)));
	let max = $derived(Math.max(1, ...totals));
	/** Room on the right for the gridlines' numbers. */
	const GUTTER = 28;
	let plot = $derived(Math.max(1, width - GUTTER));
	let barWidth = $derived(Math.max(2, plot / Math.max(1, slots.length) - GAP));
	// Gridlines at round numbers.
	let ticks = $derived.by(() => {
		const step = niceStep(max / 3);
		const out: number[] = [];
		for (let v = step; v <= max; v += step) out.push(v);
		return out;
	});

	function niceStep(raw: number): number {
		if (raw <= 1) return 1;
		const p = 10 ** Math.floor(Math.log10(raw));
		const n = raw / p;
		return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 5 ? 5 : 10) * p;
	}

	function y(value: number): number {
		return height - (value / max) * height;
	}

	/** The stacked segments of slot `i`, bottom up. */
	function segments(i: number): { key: string; color: string; top: number; h: number }[] {
		let base = 0;
		const out = [];
		for (const s of series) {
			const v = slots[i].values[s.key] ?? 0;
			if (v <= 0) continue;
			const top = y(base + v);
			const h = y(base) - top;
			out.push({ key: s.key, color: s.color, top, h });
			base += v;
		}
		return out;
	}

	function pointer(event: PointerEvent) {
		const rect = (event.currentTarget as SVGElement).getBoundingClientRect();
		const i = Math.floor((event.clientX - rect.left) / (barWidth + GAP));
		hover = i >= 0 && i < slots.length ? i : null;
	}
</script>

<div class="relative" bind:clientWidth={width}>
	{#if series.length > 1}
		<ul class="mb-2 flex flex-wrap gap-x-4 gap-y-1 text-xs text-fg-muted" aria-hidden="true">
			{#each series as s (s.key)}
				<li class="flex items-center gap-1.5">
					<span class="size-2.5 rounded-sm" style:background={s.color}></span>{s.label}
				</li>
			{/each}
		</ul>
	{/if}
	<svg
		{width}
		{height}
		viewBox="0 0 {width} {height}"
		class="block overflow-visible"
		role="img"
		aria-label={label}
		onpointermove={pointer}
		onpointerleave={() => (hover = null)}
	>
		{#each ticks as t (t)}
			<line x1="0" x2={plot} y1={y(t)} y2={y(t)} class="stroke-border" stroke-dasharray="2 3" />
			<text x={width} y={y(t) + 3} text-anchor="end" class="fill-fg-subtle text-[10px]">{t}</text>
		{/each}
		<line x1="0" x2={plot} y1={height} y2={height} class="stroke-border-strong" />
		{#each slots as slot, i (slot.at)}
			{@const x = i * (barWidth + GAP)}
			{#if hover === i}
				<rect {x} y="0" width={barWidth} {height} class="fill-surface-sunken" />
			{/if}
			{#if totals[i] === 0}
				<rect {x} y={height - 2} width={barWidth} height="2" rx="1" class="fill-border" />
			{:else}
				{@const segs = segments(i)}
				{#each segs as seg, j (seg.key)}
					<!-- A 2px surface gap above each segment under another; the top one rounded. -->
					{@const last = j === segs.length - 1}
					<rect
						{x}
						y={last ? seg.top : seg.top + GAP}
						width={barWidth}
						height={Math.max(1, last ? seg.h : seg.h - GAP)}
						rx={last ? Math.min(3, barWidth / 2) : 0}
						fill={seg.color}
					/>
				{/each}
			{/if}
		{/each}
	</svg>
	{#if hover !== null}
		{@const slot = slots[hover]}
		<div
			class="pointer-events-none absolute z-10 min-w-36 -translate-x-1/2 rounded-control border border-border bg-surface-raised px-3 py-2 text-xs shadow-card"
			style:left="{Math.min(Math.max((hover + 0.5) * (barWidth + GAP), 72), width - 72)}px"
			style:top="{series.length > 1 ? 24 : 0}px"
			role="presentation"
		>
			<p class="font-semibold text-fg">{slotLabel(slot.at, slotSeconds)}</p>
			{#each series as s (s.key)}
				<p class="mt-0.5 flex items-center gap-1.5 text-fg-muted">
					<span class="size-2 rounded-sm" style:background={s.color}></span>
					<span class="flex-1">{s.label}</span>
					<span class="font-medium text-fg tabular-nums">{slot.values[s.key] ?? 0}</span>
				</p>
			{/each}
		</div>
	{/if}
	<!-- sr-only on a wrapper: a <caption> renders outside its table's box, so it would escape a clipped table. -->
	<div class="sr-only">
		<table>
			<caption>{label}</caption>
			<thead>
				<tr>
					<th scope="col">From</th>
					{#each series as s (s.key)}<th scope="col">{s.label}</th>{/each}
				</tr>
			</thead>
			<tbody>
				{#each slots as slot (slot.at)}
					<tr>
						<th scope="row">{slotLabel(slot.at, slotSeconds)}</th>
						{#each series as s (s.key)}<td>{slot.values[s.key] ?? 0}</td>{/each}
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
</div>

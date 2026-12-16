<!--
	A dashboard widget: a title, and its answer as a number, a table, a chart
	(with a table view of the same numbers) or a code visual's drawing (an
	SVG cleaned on the server, shown as an image so it can't run anything).
	Placed on a grid (`fill`), it takes its cell's height.
-->
<script lang="ts">
	import { shape, type Answer, type NumberFormat, type Threshold, type Viz } from './data';
	import BarChart from './charts/BarChart.svelte';
	import LineChart from './charts/LineChart.svelte';
	import NumberView from './charts/NumberView.svelte';
	import PieChart from './charts/PieChart.svelte';
	import TableView from './charts/TableView.svelte';

	type Props = {
		title: string;
		viz: Viz;
		answer?: Answer | null;
		/** Why there's no answer, e.g. "You can't see this data". */
		problem?: string | null;
		width?: number;
		/** Series colors (`#rrggbb`) instead of the palette. */
		colors?: string[] | null;
		format?: NumberFormat | null;
		thresholds?: Threshold[] | null;
		/** A code visual's drawing. */
		svg?: string | null;
		/** Fill a grid cell (its parent places and sizes it). */
		fill?: boolean;
	};
	let {
		title,
		viz,
		answer = null,
		problem = null,
		width = 6,
		colors = null,
		format = null,
		thresholds = null,
		svg = null,
		fill = false
	}: Props = $props();
	let asTable = $state(false);
	let shaped = $derived(
		answer && viz !== 'number' && viz !== 'table' && viz !== 'code' ? shape(answer) : null
	);
	let palette = $derived(
		(colors ?? [])
			.slice(0, 8)
			.map((c, i) => `--viz-${i + 1}: ${c}`)
			.join('; ')
	);
	const svgSrc = (s: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(s)}`;
</script>

<section
	class="hx-viz flex min-w-0 flex-col gap-3 rounded-card border border-border bg-surface p-4 shadow-card {fill
		? 'h-full min-h-0 overflow-hidden'
		: 'col-span-full md:col-span-(--w)'}"
	style="--w: {width}; {palette}"
	aria-label={title}
>
	<header class="flex items-start justify-between gap-2">
		<h3 class="text-sm font-medium text-fg-muted">{title}</h3>
		{#if (shaped || viz === 'code') && answer && answer.rows.length > 0}
			<button
				type="button"
				class="text-xs text-fg-muted hover:text-fg"
				aria-pressed={asTable}
				onclick={() => (asTable = !asTable)}
			>
				{asTable ? (viz === 'code' ? 'Drawing' : 'Chart') : 'Table'}
			</button>
		{/if}
	</header>
	<div class="flex min-h-0 flex-1 flex-col {fill ? 'overflow-auto' : ''}">
		{#if problem && !(viz === 'code' && answer)}
			<p class="text-sm text-fg-muted">{problem}</p>
		{:else if !answer}
			<p class="text-sm text-fg-muted">Loading…</p>
		{:else if viz === 'number'}
			<NumberView {answer} {format} {thresholds} />
		{:else if viz === 'code' && !asTable}
			{#if svg}
				<img src={svgSrc(svg)} alt={title} class="min-h-0 w-full flex-1 object-contain" />
			{:else}
				<p class="text-sm text-fg-muted" role="alert">{problem ?? 'Nothing drawn.'}</p>
			{/if}
		{:else if answer.rows.length === 0}
			<p class="text-sm text-fg-muted">Nothing in this range.</p>
		{:else if viz === 'table' || viz === 'code' || asTable}
			<TableView {answer} label={title} {format} {thresholds} {fill} />
		{:else if shaped && viz === 'pie'}
			<PieChart data={shaped} />
		{:else if shaped && (viz === 'line' || viz === 'area')}
			<LineChart data={shaped} area={viz === 'area'} />
		{:else if shaped}
			<BarChart data={shaped} />
		{/if}
	</div>
	{#if answer?.truncated}<p class="text-xs text-fg-subtle">
			Showing the first {answer.rows.length}.
		</p>{/if}
</section>

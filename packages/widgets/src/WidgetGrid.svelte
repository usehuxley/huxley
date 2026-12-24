<!--
	A grid of placed widgets (ADR-134): 12 columns and 80px rows, each cell at
	its column and row, spanning its width and height. On a phone the cells
	stack in reading order. Cells hold a widget (with its result), text, or a
	panel the page draws (`panel`; a panel cell is left out without it).
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { Answer, GridCell } from './data';
	import TextBlock from './TextBlock.svelte';
	import Widget from './Widget.svelte';

	let {
		cells,
		label = 'Widgets',
		empty,
		panel
	}: {
		cells: GridCell[];
		label?: string;
		empty?: Snippet;
		/** Draws a panel cell (`cell.panel`). */
		panel?: Snippet<[GridCell]>;
	} = $props();
	let sorted = $derived(
		[...cells].filter((c) => !c.panel || panel).sort((a, b) => a.y - b.y || a.x - b.x)
	);
</script>

{#if sorted.length === 0}
	{@render empty?.()}
{:else}
	<div class="hx-grid grid grid-cols-1 gap-4 md:grid-cols-12" role="list" aria-label={label}>
		{#each sorted as c (c.id)}
			<div
				class="hx-cell min-w-0"
				role="listitem"
				style="--x: {c.x + 1}; --y: {c.y + 1}; --w: {c.w}; --h: {c.h}"
			>
				{#if c.panel && panel}
					{@render panel(c)}
				{:else if c.text}
					<TextBlock heading={c.text.heading} body={c.text.body} />
				{:else}
					<Widget
						title={c.title ?? ''}
						viz={c.visual?.type ?? 'table'}
						answer={(c.result?.answer as Answer | null | undefined) ?? null}
						problem={c.result?.problem ?? null}
						svg={c.result?.svg ?? null}
						colors={c.visual?.colors}
						format={c.visual?.format}
						thresholds={c.visual?.thresholds}
						fill
					/>
				{/if}
			</div>
		{/each}
	</div>
{/if}

<style>
	.hx-cell {
		min-height: calc(var(--h) * 64px);
	}
	@media (min-width: 48rem) {
		.hx-grid {
			grid-auto-rows: 80px;
		}
		.hx-cell {
			min-height: 0;
			grid-column: var(--x) / span var(--w);
			grid-row: var(--y) / span var(--h);
		}
	}
</style>

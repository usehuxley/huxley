<script lang="ts">
	/** Tiny bars: how a count spread over a period, at a glance. */
	let {
		values,
		width = 64,
		height = 18,
		label
	}: { values: number[]; width?: number; height?: number; label: string } = $props();

	let max = $derived(Math.max(1, ...values));
	let step = $derived(width / Math.max(1, values.length));
</script>

<svg {width} {height} viewBox="0 0 {width} {height}" role="img" aria-label={label} class="block">
	<line x1="0" x2={width} y1={height - 0.5} y2={height - 0.5} class="stroke-border" />
	{#each values as v, i (i)}
		{#if v > 0}
			{@const h = Math.max(2, (v / max) * (height - 1))}
			<rect
				x={i * step}
				y={height - h}
				width={Math.max(1, step - 1)}
				height={h}
				rx="0.5"
				class="fill-danger"
			/>
		{/if}
	{/each}
</svg>

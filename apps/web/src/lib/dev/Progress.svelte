<script lang="ts">
	/** Points (or stories, when nothing is estimated) done of the total, as a bar. */
	let {
		stories,
		storiesDone,
		points,
		pointsDone
	}: { stories: number; storiesDone: number; points: number; pointsDone: number } = $props();
	let byPoints = $derived(points > 0);
	let total = $derived(byPoints ? points : stories);
	let done = $derived(byPoints ? pointsDone : storiesDone);
	let percent = $derived(total ? Math.round((done / total) * 100) : 0);
</script>

<div class="flex flex-col gap-1">
	<div
		class="h-1.5 overflow-hidden rounded-full bg-surface-sunken"
		role="progressbar"
		aria-valuenow={percent}
		aria-valuemin={0}
		aria-valuemax={100}
		aria-label="Done"
	>
		<div class="h-full rounded-full bg-success" style:width="{percent}%"></div>
	</div>
	<p class="text-xs text-fg-muted tabular-nums">
		{`${storiesDone} of ${stories} stories done${byPoints ? ` · ${pointsDone} of ${points} points` : ''}`}
	</p>
</div>

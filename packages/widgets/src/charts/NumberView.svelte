<script lang="ts">
	import {
		formatNumber,
		formatValue,
		thresholdColor,
		type Answer,
		type NumberFormat,
		type Threshold
	} from '../data';

	let {
		answer,
		format = null,
		thresholds = null
	}: { answer: Answer; format?: NumberFormat | null; thresholds?: Threshold[] | null } = $props();
	let column = $derived(answer.columns[answer.columns.length - 1]);
	let value = $derived(answer.rows[0]?.[answer.columns.length - 1] ?? null);
	let tint = $derived(thresholdColor(value, thresholds));
</script>

{#if value === null}
	<p class="text-3xl font-semibold text-fg-subtle">–</p>
	<p class="text-xs text-fg-muted">No data in this range</p>
{:else}
	<p class="text-3xl font-semibold text-fg tabular-nums" style:color={tint}>
		{typeof value === 'number'
			? formatNumber(value, format)
			: formatValue(value, column?.kind ?? 'number')}
	</p>
{/if}

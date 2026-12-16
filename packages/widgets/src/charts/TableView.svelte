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
		label,
		format = null,
		thresholds = null,
		fill = false
	}: {
		answer: Answer;
		label: string;
		format?: NumberFormat | null;
		thresholds?: Threshold[] | null;
		/** Fill the space it's given (a placed widget) rather than a set height. */
		fill?: boolean;
	} = $props();
	const cell = (value: unknown, kind: string) =>
		kind === 'number' && typeof value === 'number'
			? formatNumber(value, format)
			: formatValue(value, kind);
</script>

<div class="{fill ? 'min-h-0 flex-1' : 'max-h-80'} overflow-auto">
	<table class="w-full text-sm" aria-label={label}>
		<thead class="sticky top-0 bg-surface">
			<tr class="border-b border-border text-left text-xs text-fg-muted">
				{#each answer.columns as c (c.key)}
					<th scope="col" class="py-1.5 pr-3 font-medium {c.kind === 'number' ? 'text-right' : ''}">
						{c.label}
					</th>
				{/each}
			</tr>
		</thead>
		<tbody>
			{#each answer.rows as row, i (i)}
				<tr class="border-b border-border last:border-0">
					{#each answer.columns as c, j (c.key)}
						<td
							class="py-1.5 pr-3 text-fg {c.kind === 'number' ? 'text-right tabular-nums' : ''}"
							style:color={c.kind === 'number' ? thresholdColor(row[j], thresholds) : null}
						>
							{cell(row[j], c.kind)}
						</td>
					{/each}
				</tr>
			{/each}
		</tbody>
	</table>
</div>

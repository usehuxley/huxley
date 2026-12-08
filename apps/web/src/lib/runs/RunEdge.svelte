<script lang="ts">
	import { BaseEdge, EdgeLabel, getSmoothStepPath, type EdgeProps } from '@xyflow/svelte';
	import { GAP_Y, type Direction } from '#lib/workflows/editor/layout.ts';
	import type { EdgeState } from './graph.ts';

	let {
		sourceX,
		sourceY,
		targetX,
		targetY,
		sourcePosition,
		targetPosition,
		data
	}: EdgeProps & {
		data?: { label?: string; state?: EdgeState; join?: boolean; direction?: Direction };
	} = $props();

	let path = $derived(
		getSmoothStepPath({
			sourceX,
			sourceY,
			targetX,
			targetY,
			sourcePosition,
			targetPosition,
			borderRadius: 12,
			...(data?.join
				? data.direction === 'right'
					? { centerX: targetX - GAP_Y / 2 }
					: { centerY: targetY - GAP_Y / 2 }
				: {})
		})
	);
	let stroke = $derived(
		data?.state === 'failed'
			? 'var(--color-danger)'
			: data?.state === 'taken'
				? 'var(--color-success)'
				: 'var(--color-border-strong)'
	);
</script>

<BaseEdge
	path={path[0]}
	style="stroke: {stroke}; stroke-width: {data?.state === 'none' ? 1.5 : 2.5}{data?.state === 'none'
		? '; stroke-dasharray: 4 4'
		: ''}"
/>
{#if data?.label}
	<EdgeLabel
		x={data.direction === 'right' ? targetX - 64 : targetX}
		y={data.direction === 'right' ? targetY - 22 : sourceY + 22}
		class="nodrag nopan"
	>
		<span
			class="rounded-full border border-border bg-surface px-2 py-0.5 text-[11px] font-medium text-fg-muted"
		>
			{data.label}
		</span>
	</EdgeLabel>
{/if}

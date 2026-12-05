<!--
	A for each's way back: from its join (where an item's steps end) to the
	step itself, beside the step and its body, so it's plain which step the
	join belongs to and that the next item starts over there.
-->
<script lang="ts">
	import { BaseEdge, EdgeLabel, type EdgeProps } from '@xyflow/svelte';
	import { MARKER, NODE_HEIGHT, NODE_WIDTH, type Direction } from './layout.ts';

	let {
		sourceX,
		sourceY,
		targetX,
		targetY,
		markerEnd,
		data
	}: EdgeProps & {
		data?: { label?: string; direction?: Direction; loop?: { across: number } };
	} = $props();

	let across = $derived(data?.loop?.across ?? 0);
	// Top to bottom: out of the join's left side, up the left, into the
	// step's left side. Left to right: out of the join's top, along above,
	// down into the step's top. (The handles are the join's exit and the
	// step's entry; the path is drawn from the nodes' sides.)
	let geometry = $derived.by(() => {
		if (data?.direction === 'right') {
			const joinX = sourceX - MARKER / 2;
			const joinTop = sourceY - MARKER / 2;
			const stepX = targetX + NODE_WIDTH / 2;
			const stepTop = targetY - NODE_HEIGHT / 2;
			return {
				path: `M ${joinX} ${joinTop} V ${across} H ${stepX} V ${stepTop}`,
				label: { x: (joinX + stepX) / 2, y: across }
			};
		}
		const joinY = sourceY - MARKER / 2;
		const joinLeft = sourceX - MARKER / 2;
		const stepY = targetY + NODE_HEIGHT / 2;
		const stepLeft = targetX - NODE_WIDTH / 2;
		// The label goes on the stretch along the bottom, out of the join:
		// nothing else is there. (Up the side, it'd sit over the steps.)
		return {
			path: `M ${joinLeft} ${joinY} H ${across} V ${stepY} H ${stepLeft}`,
			label: { x: (across + joinLeft) / 2, y: joinY }
		};
	});
</script>

<BaseEdge
	path={geometry.path}
	{markerEnd}
	class="!stroke-warning/60"
	style="stroke-width: 1.5; stroke-dasharray: 5 4"
/>
{#if data?.label}
	<EdgeLabel x={geometry.label.x} y={geometry.label.y} class="nodrag nopan">
		<span
			class="rounded-full border border-warning/40 bg-surface px-2 py-0.5 text-[11px] font-medium whitespace-nowrap text-warning"
		>
			{data.label}
		</span>
	</EdgeLabel>
{/if}

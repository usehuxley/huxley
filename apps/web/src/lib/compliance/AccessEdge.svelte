<!--
	An edge on the access map's graph (`edgeGeometry`): a curve through the
	gap between its nodes' columns, its label in the middle of that gap.
	With many edges, only the edges of the node or edge under the pointer
	are labelled (and drawn stronger), unless every label is asked for.
-->
<script lang="ts">
	import { BaseEdge, EdgeLabel, type EdgeProps } from '@xyflow/svelte';
	import { edgeGeometry, type GraphFocus } from './access.ts';

	let {
		id,
		source,
		target,
		sourceX,
		sourceY,
		targetX,
		targetY,
		label,
		markerEnd,
		data
	}: EdgeProps & { data?: { focus: GraphFocus; shift?: number } } = $props();

	let g = $derived(edgeGeometry(sourceX, sourceY, targetX, targetY, data?.shift ?? 0));
	let lit = $derived(
		data?.focus.edge === id || data?.focus.node === source || data?.focus.node === target
	);
	let labelled = $derived(Boolean(label) && (data?.focus.all || lit));
</script>

<BaseEdge
	{id}
	path={g.path}
	markerEnd={g.reversed ? undefined : markerEnd}
	markerStart={g.reversed ? markerEnd : undefined}
	class={lit ? 'access-edge-lit' : undefined}
/>
{#if labelled}
	<EdgeLabel
		x={g.labelX}
		y={g.labelY}
		class="access-edge-label{lit ? ' access-edge-label-lit' : ''}"
		data-testid="access-edge-label"
	>
		{label}
	</EdgeLabel>
{/if}

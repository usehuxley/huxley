<!--
	A node on the access map's graph: its kind's icon, colour and name
	(`node-kinds.ts`), its own name, and on the right its score or what a
	compromise gained over it. The frame (border) shows the risk band or
	the compromise, as the legend says.
-->
<script lang="ts">
	import { Handle, Position } from '@xyflow/svelte';
	import { NODE_HEIGHT, NODE_WIDTH } from './access.ts';
	import { nodeKindStyle, NODE_KIND_STYLES } from './node-kinds.ts';

	let {
		data
	}: {
		data: { name: string; kind: string; detail?: string; detailClass?: string; frame: string };
	} = $props();

	let style = $derived(nodeKindStyle(data.kind));
	let kindLabel = $derived(
		NODE_KIND_STYLES[data.kind] ? style.label : data.kind.replaceAll('_', ' ') || style.label
	);
	let Icon = $derived(style.icon);
</script>

<Handle type="target" position={Position.Left} isConnectable={false} class="!opacity-0" />
<div
	class="access-card relative flex items-center gap-2.5 overflow-hidden rounded-control border bg-surface py-2 pr-2.5 pl-3.5 shadow-card {data.frame}"
	style:width="{NODE_WIDTH}px"
	style:height="{NODE_HEIGHT}px"
	data-kind={data.kind}
>
	<span class="absolute inset-y-0 left-0 w-1 {style.bar}" aria-hidden="true"></span>
	<span class="flex size-8 shrink-0 items-center justify-center rounded-control {style.tone}">
		<Icon size={16} aria-hidden="true" />
	</span>
	<span class="min-w-0 flex-1">
		<span class="flex items-baseline justify-between gap-2">
			<span class="truncate text-[10px] font-semibold tracking-wide text-fg-muted uppercase">
				{kindLabel}
			</span>
			{#if data.detail}
				<span class="shrink-0 text-[11px] font-semibold tabular-nums {data.detailClass ?? ''}">
					{data.detail}
				</span>
			{/if}
		</span>
		<span class="block truncate text-[13px] leading-5 font-medium text-fg" title={data.name}>
			{data.name}
		</span>
	</span>
</div>
<Handle type="source" position={Position.Right} isConnectable={false} class="!opacity-0" />

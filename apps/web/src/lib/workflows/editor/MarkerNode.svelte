<script lang="ts">
	import { Handle, Position } from '@xyflow/svelte';
	import { Flag, Play, TriangleAlert } from '@lucide/svelte';
	import { Badge } from '@usehuxley/ui';
	import type { Direction } from './layout.ts';
	import type { EditorContext } from './context.ts';
	import { TRIGGERS_KEY } from './problems.ts';
	import { TRIGGERS_PATH } from './triggers.ts';
	import { pathKey } from './catalog.ts';

	let {
		data
	}: {
		data: {
			kind: 'start' | 'end' | 'join' | 'empty';
			title?: string;
			detail?: string;
			failure?: boolean;
			direction?: Direction;
			/** Given on the workflow's start: selecting it edits the triggers. */
			editor?: EditorContext;
		};
	} = $props();

	let selected = $derived(
		!!data.editor?.selected && pathKey(data.editor.selected) === TRIGGERS_KEY
	);
	let problems = $derived(data.editor?.problems(TRIGGERS_KEY).length ?? 0);
</script>

{#snippet start()}
	<span
		class="flex size-9 shrink-0 items-center justify-center rounded-full {data.failure
			? 'bg-danger/10 text-danger'
			: 'bg-accent text-white'}"
	>
		{#if data.failure}<TriangleAlert size={18} />{:else}<Play size={16} />{/if}
	</span>
	<span class="min-w-0 flex-1">
		<span class="block text-sm font-semibold text-fg">{data.title}</span>
		<span class="block truncate text-xs text-fg-muted">{data.detail}</span>
	</span>
{/snippet}

{#if data.kind === 'start'}
	{#if data.editor}
		{@const editor = data.editor}
		<button
			type="button"
			class="nodrag flex h-[76px] w-[248px] items-center gap-3 rounded-full border bg-surface-sunken px-4 text-left transition-colors hover:border-accent {selected
				? 'border-accent ring-2 ring-accent/40'
				: problems > 0
					? 'border-warning'
					: 'border-border'}"
			aria-pressed={selected}
			aria-label="Start: {data.detail}. Edit triggers"
			onclick={() => editor.select(selected ? null : TRIGGERS_PATH)}
		>
			{@render start()}
			{#if problems > 0}<Badge tone="warning">{problems}</Badge>{/if}
		</button>
	{:else}
		<div
			class="flex h-[76px] w-[248px] items-center gap-3 rounded-full border border-border bg-surface-sunken px-4"
		>
			{@render start()}
		</div>
	{/if}
	<Handle
		type="source"
		position={data.direction === 'right' ? Position.Right : Position.Bottom}
		isConnectable={false}
		class="!opacity-0"
	/>
{:else}
	<Handle
		type="target"
		position={data.direction === 'right' ? Position.Left : Position.Top}
		isConnectable={false}
		class="!opacity-0"
	/>
	{#if data.kind === 'end'}
		<div
			class="flex size-7 items-center justify-center rounded-full border border-border bg-surface-sunken text-fg-muted"
			title="End"
		>
			<Flag size={12} />
		</div>
	{:else}
		<div
			class="size-7 rounded-full border-2 border-border bg-surface {data.kind === 'empty'
				? 'border-dashed'
				: ''}"
			title={data.kind === 'empty' ? 'No steps yet' : 'The branches meet'}
		></div>
		<Handle
			type="source"
			position={data.direction === 'right' ? Position.Right : Position.Bottom}
			isConnectable={false}
			class="!opacity-0"
		/>
	{/if}
{/if}

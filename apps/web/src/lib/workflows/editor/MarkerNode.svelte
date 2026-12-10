<script lang="ts">
	import { Handle, Position } from '@xyflow/svelte';
	import {
		ArrowDownToLine,
		Ban,
		CircleCheck,
		Flag,
		Play,
		Repeat,
		TriangleAlert,
		X
	} from '@lucide/svelte';
	import { Badge } from '@usehuxley/ui';
	import type { Direction, HandlerKey } from './layout.ts';
	import type { EditorContext } from './context.ts';
	import { OUTPUTS_PATH } from './outputs.ts';
	import { OUTPUTS_KEY, TRIGGERS_KEY } from './problems.ts';
	import { TRIGGERS_PATH } from './triggers.ts';
	import { pathKey } from './catalog.ts';

	let {
		data
	}: {
		data: {
			kind: 'start' | 'finish' | 'end' | 'join' | 'empty';
			title?: string;
			detail?: string;
			/** A completion handler's start. */
			handler?: HandlerKey;
			/** Given while the handler can come off the canvas (it's empty). */
			onremove?: () => void;
			direction?: Direction;
			/** Given on the workflow's start (selecting it edits the triggers)
			 * and its finish (the outputs). */
			editor?: EditorContext;
			/** A for each's join: the next item starts over from here. */
			loop?: boolean;
		};
	} = $props();

	let key = $derived(data.kind === 'finish' ? OUTPUTS_KEY : TRIGGERS_KEY);
	let selected = $derived(!!data.editor?.selected && pathKey(data.editor.selected) === key);
	let problems = $derived(data.editor?.problems(key).length ?? 0);
</script>

{#snippet start()}
	<span
		class="flex size-9 shrink-0 items-center justify-center rounded-full {data.handler ===
		'on_error'
			? 'bg-danger/10 text-danger'
			: data.handler === 'on_success'
				? 'bg-success-soft text-success'
				: data.handler
					? 'border border-border bg-surface text-fg-muted'
					: 'bg-accent text-white'}"
	>
		{#if data.handler === 'on_error'}<TriangleAlert size={18} />
		{:else if data.handler === 'on_success'}<CircleCheck size={18} />
		{:else if data.handler === 'on_cancel'}<Ban size={16} />
		{:else if data.handler === 'finally'}<ArrowDownToLine size={16} />
		{:else}<Play size={16} />{/if}
	</span>
	<span class="min-w-0 flex-1">
		<span class="block text-sm font-semibold text-fg">{data.title}</span>
		<span class="block truncate text-xs text-fg-muted">{data.detail}</span>
	</span>
{/snippet}

{#snippet finish()}
	<span
		class="flex size-9 shrink-0 items-center justify-center rounded-full border border-border bg-surface text-fg-muted"
	>
		<Flag size={16} />
	</span>
	<span class="min-w-0 flex-1">
		<span class="block text-sm font-semibold text-fg">{data.title}</span>
		<span class="block truncate text-xs text-fg-muted">{data.detail}</span>
	</span>
{/snippet}

{#if data.kind === 'finish'}
	<Handle
		type="target"
		position={data.direction === 'right' ? Position.Left : Position.Top}
		isConnectable={false}
		class="!opacity-0"
	/>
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
			aria-label="Finish: {data.detail}. Edit outputs"
			onclick={() => editor.select(selected ? null : OUTPUTS_PATH)}
		>
			{@render finish()}
			{#if problems > 0}<Badge tone="warning">{problems}</Badge>{/if}
		</button>
	{:else}
		<div
			class="flex h-[76px] w-[248px] items-center gap-3 rounded-full border border-border bg-surface-sunken px-4"
		>
			{@render finish()}
		</div>
	{/if}
{:else if data.kind === 'start'}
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
			{#if data.onremove}
				{@const remove = data.onremove}
				<button
					type="button"
					class="nodrag -mr-1 grid size-7 shrink-0 place-items-center rounded-full text-fg-muted hover:bg-surface hover:text-fg"
					aria-label="Remove {data.title}"
					title="Remove"
					onclick={remove}
				>
					<X size={14} />
				</button>
			{/if}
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
	{:else if data.loop}
		<div
			class="flex size-7 items-center justify-center rounded-full border-2 border-warning/60 bg-surface text-warning"
			title="The next item starts over"
		>
			<Repeat size={12} />
		</div>
		<Handle
			type="source"
			position={data.direction === 'right' ? Position.Right : Position.Bottom}
			isConnectable={false}
			class="!opacity-0"
		/>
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

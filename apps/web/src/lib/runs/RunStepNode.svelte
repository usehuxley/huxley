<script lang="ts">
	import { Handle, Position } from '@xyflow/svelte';
	import { Check, Hourglass, X } from '@lucide/svelte';
	import { stepSpec, type Step } from '#lib/workflows/editor/catalog.ts';
	import { stepIcon } from '#lib/workflows/editor/icons.ts';
	import type { Direction } from '#lib/workflows/editor/layout.ts';
	import type { StepState } from './graph.ts';

	let {
		data
	}: {
		data: {
			step: Step;
			state?: StepState;
			selected: boolean;
			/** The step the run failed at (a container it's in failed too). */
			cause: boolean;
			direction: Direction;
			onselect: (stepId: string) => void;
		};
	} = $props();

	let spec = $derived(stepSpec(data.step.type));
	let Icon = $derived(stepIcon(spec?.group, data.step.type));
	let id = $derived(String(data.step.id));
	let title = $derived(typeof data.step.name === 'string' && data.step.name ? data.step.name : id);
	const LABELS: Record<StepState, string> = {
		succeeded: 'succeeded',
		failed: 'failed',
		running: 'running',
		waiting: 'waiting',
		cancelled: 'cancelled',
		skipped: 'skipped'
	};
	let ran = $derived(data.state !== undefined && data.state !== 'skipped');
</script>

<Handle
	type="target"
	position={data.direction === 'right' ? Position.Left : Position.Top}
	isConnectable={false}
	class="!opacity-0"
/>
<button
	type="button"
	class="nodrag relative flex h-[76px] w-[248px] items-center gap-3 rounded-card border bg-surface px-3 text-left shadow-sm transition-colors {data.state ===
		'failed' && data.cause
		? 'border-danger ring-4 ring-danger/20'
		: data.state === 'failed'
			? 'border-danger/60'
			: data.selected
				? 'border-accent ring-2 ring-accent/40'
				: data.state === 'running' || data.state === 'waiting'
					? 'border-accent'
					: 'border-border'} {ran ? '' : 'opacity-50'} hover:border-accent"
	aria-pressed={data.selected}
	aria-label={`Step ${id}: ${data.state ? LABELS[data.state] : 'didn’t run'}`}
	onclick={() => data.onselect(id)}
>
	<span
		class="flex size-9 shrink-0 items-center justify-center rounded-control {data.cause
			? 'bg-danger-soft text-danger'
			: 'bg-accent-soft text-accent'}"
	>
		<Icon size={18} />
	</span>
	<span class="min-w-0 flex-1">
		<span class="block truncate text-[11px] font-medium tracking-wide text-fg-muted uppercase">
			{spec?.label ?? String(data.step.type)}
		</span>
		<span class="block truncate text-sm font-medium text-fg">{title}</span>
		<span class="block truncate font-mono text-[11px] text-fg-subtle">{id}</span>
	</span>
	{#if data.state === 'failed' && data.cause}
		<span
			class="absolute -top-2.5 -right-2.5 flex size-5 items-center justify-center rounded-full bg-danger text-danger-fg shadow"
			aria-hidden="true"
		>
			<X size={12} strokeWidth={3} />
		</span>
	{:else if data.state === 'succeeded'}
		<span
			class="absolute -top-2.5 -right-2.5 flex size-5 items-center justify-center rounded-full bg-success text-white shadow"
			aria-hidden="true"
		>
			<Check size={12} strokeWidth={3} />
		</span>
	{:else if data.state === 'waiting'}
		<span
			class="absolute -top-2.5 -right-2.5 flex size-5 items-center justify-center rounded-full bg-warning text-white shadow"
			aria-hidden="true"
		>
			<Hourglass size={11} strokeWidth={3} />
		</span>
	{:else if data.state === 'running'}
		<span
			class="absolute -top-1.5 -right-1.5 size-3 animate-pulse rounded-full bg-accent"
			aria-hidden="true"
		></span>
	{/if}
</button>
<Handle
	type="source"
	position={data.direction === 'right' ? Position.Right : Position.Bottom}
	isConnectable={false}
	class="!opacity-0"
/>

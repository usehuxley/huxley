<!--
	A field drawn on the designer's canvas the way the form shows it: its
	label, a stand-in for its control (not a real input: clicking selects
	the field) and its help. Like FormRenderer, so the page reads true.
-->
<script lang="ts">
	import { ChevronDown, Lock } from '@lucide/svelte';
	import { isDisplay } from '@usehuxley/ui';
	import type { BuilderField } from '#lib/form-renderer/builder.ts';

	let { field }: { field: BuilderField } = $props();

	const TONE_CLASS = {
		info: 'border-info bg-info-soft',
		success: 'border-success bg-success-soft',
		warning: 'border-warning bg-warning-soft',
		danger: 'border-danger bg-danger-soft'
	};

	let label = $derived(field.label.trim() || field.name);
	let choices = $derived(field.options.map((o) => o.trim()).filter(Boolean));
	const box =
		'flex min-h-8 items-center rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg-subtle';
	const placeholderFor = (f: BuilderField): string => {
		if (f.placeholder.trim()) return f.placeholder.trim();
		switch (f.kind) {
			case 'email':
				return 'name@example.com';
			case 'date':
				return 'dd/mm/yyyy';
			case 'datetime':
				return 'dd/mm/yyyy, --:--';
			case 'number':
				return '0.0';
			case 'integer':
				return '0';
			case 'time':
				return '--:--';
			case 'phone':
				return '+1 555 0100';
			case 'url':
				return 'https://';
			default:
				return '';
		}
	};
</script>

<div class="pointer-events-none flex flex-col gap-1 select-none" aria-hidden="true">
	{#if field.kind === 'header'}
		<span class="text-base font-semibold text-fg">{field.label.trim() || 'Untitled header'}</span>
		{#if field.help.trim()}<span class="text-sm text-fg-muted">{field.help.trim()}</span>{/if}
	{:else if field.kind === 'divider'}
		<hr class="my-2 border-border" />
	{:else if field.kind === 'callout'}
		<span
			class="flex flex-col gap-0.5 rounded-card border-l-4 px-3 py-2 text-sm text-fg {TONE_CLASS[
				field.tone ?? 'info'
			]}"
		>
			{#if field.label.trim()}<span class="font-semibold">{field.label.trim()}</span>{/if}
			<span class="whitespace-pre-line {field.help.trim() ? '' : 'text-fg-subtle italic'}">
				{field.help.trim() || 'What the callout says'}
			</span>
		</span>
	{:else if field.kind === 'switch'}
		<span class="flex items-center gap-2 text-sm text-fg">
			<span class="relative inline-flex h-5 w-9 items-center rounded-full bg-border-strong">
				<span class="ml-0.5 inline-block size-4 rounded-full bg-surface shadow"></span>
			</span>
			{label}
		</span>
	{:else if field.kind === 'boolean'}
		<span class="flex items-center gap-2 text-sm text-fg">
			<span class="size-4 rounded-[4px] border border-border-strong bg-surface"></span>
			{label}
		</span>
	{:else}
		<span class="text-sm font-medium text-fg">
			{label}{#if field.required}<span class="text-danger"> *</span>{/if}
		</span>
		{#if field.kind === 'multiselect'}
			<span class="flex flex-col gap-1">
				{#if field.lookup}
					<span class="text-xs text-fg-muted italic">
						Choices from {field.lookup.action || '…'}
					</span>
				{:else}
					{#each choices.slice(0, 5) as choice, i (i)}
						<span class="flex items-center gap-2 text-sm text-fg">
							<span class="size-4 rounded-[4px] border border-border-strong bg-surface"></span>
							{choice}
						</span>
					{:else}
						<span class="text-xs text-danger">No choices yet</span>
					{/each}
					{#if choices.length > 5}
						<span class="text-xs text-fg-muted">and {choices.length - 5} more</span>
					{/if}
				{/if}
			</span>
		{:else if field.kind === 'select'}
			<span class="{box} justify-between">
				<span class="truncate">
					{field.lookup
						? `Choices from ${field.lookup.action || '…'}`
						: choices.length
							? `Choose… (${choices.slice(0, 3).join(', ')}${choices.length > 3 ? ', …' : ''})`
							: 'No choices yet'}
				</span>
				<ChevronDown size={14} />
			</span>
		{:else if field.kind === 'slider'}
			<span class="flex items-center gap-2 text-xs text-fg-muted tabular-nums">
				{field.min ?? 0}
				<span class="relative h-1.5 flex-1 rounded-full bg-border">
					<span
						class="absolute top-1/2 left-0 size-3.5 -translate-y-1/2 rounded-full border-2 border-accent bg-surface"
					></span>
				</span>
				{field.max ?? 100}
			</span>
		{:else if field.kind === 'textarea'}
			<span class="{box} min-h-20 items-start">{placeholderFor(field)}</span>
		{:else if field.kind === 'secret'}
			<span class="{box} gap-1.5"><Lock size={13} /> ••••••••</span>
		{:else}
			<span class={box}>{placeholderFor(field)}</span>
		{/if}
	{/if}
	{#if field.help.trim() && !isDisplay(field.kind)}
		<span class="text-xs text-fg-muted">{field.help.trim()}</span>
	{/if}
</div>

<!--
	The form designer's canvas: the form on a page, the way it's filled in.
	Click a field to edit it in the side panel, + to add one there, drag a
	field (or use its arrows) to move it. Preview fills it in for real.
-->
<script lang="ts">
	import {
		ArrowDown,
		ArrowUp,
		Copy,
		Eye,
		GripVertical,
		PencilRuler,
		Plus,
		Trash2
	} from '@lucide/svelte';
	import { FormRenderer } from '@usehuxley/ui';
	import { duplicateField, moveField, type BuilderField } from '#lib/form-renderer/builder.ts';
	import FieldPreview from './FieldPreview.svelte';
	import { kindInfo } from './kinds.ts';

	let {
		fields = $bindable([]),
		selected = $bindable(null),
		picking = $bindable(null),
		readonly = false,
		title,
		description,
		problems,
		schema,
		ui,
		optionsUrl,
		onchange
	}: {
		fields?: BuilderField[];
		/** The field (by position) whose settings are open. */
		selected?: number | null;
		/** The gap (0: the start) whose field picker is open. */
		picking?: number | null;
		readonly?: boolean;
		/** The form's name and description, as the page heads it. */
		title: string;
		description?: string | null;
		/** Problems by field position. */
		problems: Map<number, string>;
		/** What the preview fills in: the schema and hints the fields make. */
		schema: unknown;
		ui: unknown;
		optionsUrl?: (name: string) => string;
		/** Fields were added, moved or removed. */
		onchange?: () => void;
	} = $props();

	let mode = $state<'design' | 'preview'>('design');
	let values = $state<Record<string, unknown>>({});

	const labelOf = (f: BuilderField) => f.label.trim() || f.name;
	const gapLabel = (gap: number) =>
		gap >= fields.length
			? 'Add a field at the end'
			: gap === 0
				? 'Add a field at the start'
				: `Add a field after ${labelOf(fields[gap - 1])}`;

	function select(i: number) {
		picking = null;
		selected = i;
	}
	function pick(gap: number) {
		selected = null;
		picking = gap;
	}
	function move(i: number, gap: number) {
		selected = moveField(fields, i, gap);
		onchange?.();
	}
	function remove(i: number) {
		fields.splice(i, 1);
		selected = null;
		onchange?.();
	}
	function duplicate(i: number) {
		selected = duplicateField(fields, i);
		onchange?.();
	}

	// Dragging: which field, and the gap it would land in.
	let dragging = $state<number | null>(null);
	let dropGap = $state<number | null>(null);
	/** Dropping here changes nothing: right before or after itself. */
	let noop = $derived(
		dragging === null || dropGap === null || dropGap === dragging || dropGap === dragging + 1
	);
	function over(e: DragEvent, i: number) {
		if (dragging === null) return;
		e.preventDefault();
		if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
		const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
		dropGap = e.clientY < box.top + box.height / 2 ? i : i + 1;
	}
	function drop(e: DragEvent) {
		e.preventDefault();
		if (dragging !== null && dropGap !== null && !noop) move(dragging, dropGap);
		dragging = null;
		dropGap = null;
	}
	const toolButton =
		'grid size-7 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent';
</script>

<div
	class="form-canvas absolute inset-0 overflow-y-auto bg-surface-sunken"
	role="region"
	aria-label="Form designer"
>
	<div
		class="pointer-events-none sticky top-0 z-20 flex justify-end px-3 pt-3 [&>*]:pointer-events-auto"
	>
		<div
			class="flex overflow-hidden rounded-control border border-border bg-surface shadow-sm"
			role="radiogroup"
			aria-label="Canvas"
		>
			{#each [{ value: 'design', label: 'Design', Icon: PencilRuler }, { value: 'preview', label: 'Preview', Icon: Eye }] as const as option (option.value)}
				<button
					type="button"
					role="radio"
					aria-checked={mode === option.value}
					class="flex h-8 items-center gap-1.5 px-2.5 text-[12.5px] font-semibold {mode ===
					option.value
						? 'bg-accent text-white'
						: 'text-fg-muted hover:bg-surface-sunken hover:text-fg'}"
					onclick={() => (mode = option.value)}
				>
					<option.Icon size={14} />
					{option.label}
				</button>
			{/each}
		</div>
	</div>

	<div class="mx-auto mt-3 w-full max-w-2xl px-4 pb-16 sm:px-6">
		<div class="rounded-card border border-border bg-surface shadow-sm">
			<!-- The page's heading: what people see first. Selecting it shows the form's settings. -->
			<button
				type="button"
				class="block w-full rounded-t-card border-b border-border px-6 pt-6 pb-5 text-left hover:bg-surface-sunken/50 {selected ===
					null && picking === null
					? 'bg-accent-soft/40'
					: ''}"
				aria-label="Form settings"
				onclick={() => {
					selected = null;
					picking = null;
				}}
			>
				<span class="block text-xl font-semibold text-fg">{title}</span>
				{#if description}<span class="mt-1 block text-sm text-fg-muted">{description}</span>{/if}
			</button>

			{#if mode === 'preview'}
				<div class="px-6 py-5" aria-label="Form preview" role="group">
					{#if fields.length === 0}
						<p class="text-sm text-fg-muted">No fields yet.</p>
					{:else}
						<FormRenderer {schema} {ui} bind:values idPrefix="preview" {optionsUrl} />
						<div class="mt-5">
							<span
								class="inline-flex h-9 items-center rounded-control bg-accent px-4 text-sm font-semibold text-white opacity-60"
								aria-hidden="true"
							>
								Submit
							</span>
						</div>
						<p class="mt-3 text-xs text-fg-muted">
							Try it: fields shown only for some answers come and go. Nothing is submitted.
						</p>
					{/if}
				</div>
			{:else}
				<ol class="flex flex-col px-3 py-3" aria-label="Fields">
					{#each fields as field, i (i)}
						{@const info = kindInfo(field.kind)}
						{@const problem = problems.get(i)}
						{#if !readonly}
							{@render gap(i)}
						{/if}
						<li
							class="group relative rounded-card border px-3 py-3 transition-colors {selected === i
								? 'border-accent bg-accent-soft/30 ring-1 ring-accent'
								: problem
									? 'border-warning/60 hover:border-warning'
									: 'border-transparent hover:border-border-strong'} {dragging === i
								? 'opacity-40'
								: ''}"
							draggable={!readonly}
							ondragstart={(e) => {
								dragging = i;
								selected = i;
								picking = null;
								e.dataTransfer?.setData('text/plain', String(i));
								if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
							}}
							ondragover={(e) => over(e, i)}
							ondrop={drop}
							ondragend={() => {
								dragging = null;
								dropGap = null;
							}}
						>
							{#if !noop && dropGap === i}
								<span class="absolute -top-[3px] right-2 left-2 h-[3px] rounded bg-accent"></span>
							{/if}
							{#if !noop && dropGap === i + 1 && i === fields.length - 1}
								<span class="absolute right-2 -bottom-[3px] left-2 h-[3px] rounded bg-accent"
								></span>
							{/if}
							<FieldPreview {field} />
							<span
								class="mt-2 flex flex-wrap items-center gap-1.5 text-[11px] text-fg-subtle"
								aria-hidden="true"
							>
								<span class="inline-flex items-center gap-1">
									<span class={info.text}><info.icon size={12} /></span>
									{info.label}
								</span>
								<span>·</span>
								<span class="font-mono">{field.name}</span>
								{#if field.showIf?.field}
									<span>·</span>
									<span>
										shown when {field.showIf.field}
										{field.showIf.values.trim()
											? `is ${field.showIf.values.trim()}`
											: 'is answered'}
									</span>
								{/if}
							</span>
							{#if problem}<p class="mt-1 text-xs text-warning">{problem}</p>{/if}
							<!-- Selects the field: over the card, under its tools. -->
							<button
								type="button"
								class="absolute inset-0 z-0 rounded-card focus-visible:outline-2 focus-visible:outline-accent"
								aria-label="Field {labelOf(field)}"
								aria-pressed={selected === i}
								onclick={() => select(i)}
							></button>
							{#if !readonly}
								<span
									class="absolute top-2 -left-[22px] z-10 hidden cursor-grab text-fg-subtle group-hover:block"
									aria-hidden="true"
									title="Drag to move"
								>
									<GripVertical size={16} />
								</span>
								<span
									class="absolute top-2 right-2 z-10 items-center gap-0.5 rounded-control border border-border bg-surface p-0.5 shadow-sm {selected ===
									i
										? 'flex'
										: 'hidden group-focus-within:flex group-hover:flex'}"
									role="toolbar"
									aria-label="{labelOf(field)} tools"
								>
									<button
										type="button"
										class={toolButton}
										aria-label="Move up"
										title="Move up"
										disabled={i === 0}
										onclick={() => move(i, i - 1)}
									>
										<ArrowUp size={14} />
									</button>
									<button
										type="button"
										class={toolButton}
										aria-label="Move down"
										title="Move down"
										disabled={i === fields.length - 1}
										onclick={() => move(i, i + 2)}
									>
										<ArrowDown size={14} />
									</button>
									<button
										type="button"
										class={toolButton}
										aria-label="Duplicate"
										title="Duplicate"
										onclick={() => duplicate(i)}
									>
										<Copy size={14} />
									</button>
									<button
										type="button"
										class="{toolButton} hover:text-danger"
										aria-label="Remove field"
										title="Remove"
										onclick={() => remove(i)}
									>
										<Trash2 size={14} />
									</button>
								</span>
							{/if}
						</li>
					{/each}
				</ol>
				<div class="px-6 pb-6">
					{#if fields.length === 0}
						<p class="mb-3 text-sm text-fg-muted">
							No fields yet. {readonly
								? ''
								: 'Add the first one: pick what kind of answer it takes.'}
						</p>
					{/if}
					{#if !readonly}
						<button
							type="button"
							class="flex w-full items-center justify-center gap-1.5 rounded-card border border-dashed py-3 text-sm font-semibold {picking ===
							fields.length
								? 'border-accent bg-accent-soft/40 text-accent'
								: 'border-border-strong text-fg-muted hover:border-accent hover:text-accent'}"
							aria-label={gapLabel(fields.length)}
							aria-pressed={picking === fields.length}
							onclick={() => pick(fields.length)}
						>
							<Plus size={15} /> Add a Field
						</button>
					{/if}
				</div>
			{/if}
		</div>
	</div>
</div>

{#snippet gap(at: number)}
	<!-- A + between fields (the first only shows on hover). -->
	<li class="group/gap relative flex h-4 items-center justify-center" aria-hidden={false}>
		<span
			class="absolute right-3 left-3 h-px {picking === at
				? 'bg-accent'
				: 'bg-transparent group-hover/gap:bg-border'}"
		></span>
		<button
			type="button"
			class="relative z-10 grid size-5 place-items-center rounded-full border shadow-sm transition-opacity {picking ===
			at
				? 'border-accent bg-accent text-white opacity-100'
				: 'border-border bg-surface text-fg-muted opacity-0 group-hover/gap:opacity-100 hover:border-accent hover:bg-accent hover:text-white focus-visible:opacity-100'}"
			aria-label={gapLabel(at)}
			aria-pressed={picking === at}
			title={gapLabel(at)}
			onclick={() => pick(at)}
		>
			<Plus size={12} />
		</button>
	</li>
{/snippet}

<style>
	/* Dots, like the workflow canvas. */
	.form-canvas {
		background-image: radial-gradient(var(--color-border) 1px, transparent 1px);
		background-size: 20px 20px;
	}
</style>

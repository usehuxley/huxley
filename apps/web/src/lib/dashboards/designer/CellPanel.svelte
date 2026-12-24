<!--
	The side panel for the selected cell: where it is, and what it holds. A
	library widget (which one, its title here), a one-off widget (its title,
	Data and Visual panels) or text (a heading and paragraphs).
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ExternalLink, Trash2, X } from '@lucide/svelte';
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import DataPanel from '#lib/widgets/DataPanel.svelte';
	import VisualPanel from '#lib/widgets/VisualPanel.svelte';
	import type { Source } from '#lib/widgets/spec.ts';
	import { clamp, type Cell, type LibraryWidget } from '../grid.ts';
	import { PANELS, panelInfo } from '#lib/home/panels.ts';

	let {
		cell = $bindable(),
		library,
		sources,
		portalSources,
		readonly = false,
		onchange,
		onremove,
		onclose
	}: {
		cell: Cell;
		/** The library widgets it can place, by key. */
		library: LibraryWidget[];
		sources: Source[];
		portalSources: string[];
		readonly?: boolean;
		/** The cell's place changed (to settle the grid). */
		onchange: () => void;
		onremove: () => void;
		onclose: () => void;
	} = $props();

	let tab = $state<'data' | 'visual'>('data');
	let placed = $derived(library.find((w) => w.key === cell.widget));
	const head = 'text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase';

	function setPlace(field: 'x' | 'y' | 'w' | 'h', value: number) {
		const next = clamp({ ...cell, [field]: Number.isFinite(value) ? value : cell[field] });
		cell.x = next.x;
		cell.y = next.y;
		cell.w = next.w;
		cell.h = next.h;
		onchange();
	}
</script>

<div class="flex min-h-0 flex-1 flex-col" aria-label="Cell">
	<div class="flex items-center justify-between gap-2 border-b border-border px-4 py-2.5">
		<h2 class="text-[13px] font-bold text-fg">
			{cell.panel
				? 'Panel'
				: cell.text
					? 'Text'
					: cell.widget
						? 'Library Widget'
						: 'One-Off Widget'}
		</h2>
		<div class="flex items-center gap-1">
			{#if !readonly}
				<Button size="sm" variant="ghost" onclick={onremove} aria-label="Remove this cell">
					<Trash2 size={14} /> Remove
				</Button>
			{/if}
			<Button size="sm" variant="ghost" onclick={onclose} aria-label="Close the cell">
				<X size={14} />
			</Button>
		</div>
	</div>
	<div class="min-h-0 flex-1 overflow-y-auto p-4">
		<div class="flex flex-col gap-5">
			<section class="flex flex-col gap-2">
				<h3 class={head}>Place</h3>
				<div class="grid grid-cols-4 gap-2">
					{#each [['x', 'Column'], ['y', 'Row'], ['w', 'Width'], ['h', 'Height']] as const as [field, label] (field)}
						<Field {label} for="cell-{field}">
							<Input
								id="cell-{field}"
								type="number"
								min={field === 'w' || field === 'h' ? 1 : field === 'x' ? 1 : 1}
								disabled={readonly}
								value={field === 'x' || field === 'y' ? cell[field] + 1 : cell[field]}
								onchange={(e: Event) => {
									const v = Number((e.currentTarget as HTMLInputElement).value);
									setPlace(field, field === 'x' || field === 'y' ? v - 1 : v);
								}}
							/>
						</Field>
					{/each}
				</div>
			</section>

			{#if cell.panel}
				<section class="flex flex-col gap-3">
					<Field label="Panel" for="cell-panel">
						<Select
							id="cell-panel"
							disabled={readonly}
							bind:value={cell.panel}
							options={PANELS.map((p) => ({ value: p.value, label: p.title }))}
						/>
					</Field>
					<Field label="Title here" for="cell-title" hint="Leave empty to use the panel’s name.">
						<Input
							id="cell-title"
							disabled={readonly}
							maxlength={100}
							placeholder={panelInfo(cell.panel)?.title ?? ''}
							value={cell.title ?? ''}
							oninput={(e: Event) =>
								(cell.title = (e.currentTarget as HTMLInputElement).value.trim()
									? (e.currentTarget as HTMLInputElement).value
									: null)}
						/>
					</Field>
					<p class="text-[12.5px] text-fg-muted">
						{panelInfo(cell.panel)?.description} Each person sees their own; people who can’t use it don’t
						see it, and the cells below move up.
					</p>
				</section>
			{:else if cell.text}
				<section class="flex flex-col gap-3">
					<Field label="Heading" for="cell-heading">
						<Input
							id="cell-heading"
							disabled={readonly}
							maxlength={200}
							value={cell.text.heading ?? ''}
							oninput={(e: Event) => {
								if (cell.text)
									cell.text.heading = (e.currentTarget as HTMLInputElement).value || null;
							}}
						/>
					</Field>
					<Field label="Text" for="cell-body" hint="Blank lines start new paragraphs.">
						<textarea
							id="cell-body"
							rows={6}
							disabled={readonly}
							maxlength={4000}
							class="rounded-control border border-border bg-surface px-2 py-1 text-[13px] text-fg"
							value={cell.text.body ?? ''}
							oninput={(e: Event) => {
								if (cell.text)
									cell.text.body = (e.currentTarget as HTMLTextAreaElement).value || null;
							}}></textarea>
					</Field>
				</section>
			{:else if cell.widget !== undefined && cell.widget !== null}
				<section class="flex flex-col gap-3">
					<Field label="Widget" for="cell-widget">
						<Select
							id="cell-widget"
							disabled={readonly}
							bind:value={cell.widget}
							options={[
								...library.map((w) => ({ value: w.key, label: `${w.name} (${w.key})` })),
								...(placed
									? []
									: [{ value: cell.widget, label: `${cell.widget} (not found here)` }])
							]}
						/>
					</Field>
					<Field label="Title here" for="cell-title" hint="Leave empty to use the widget’s name.">
						<Input
							id="cell-title"
							disabled={readonly}
							maxlength={100}
							placeholder={placed?.name ?? ''}
							value={cell.title ?? ''}
							oninput={(e: Event) =>
								(cell.title = (e.currentTarget as HTMLInputElement).value.trim()
									? (e.currentTarget as HTMLInputElement).value
									: null)}
						/>
					</Field>
					{#if placed}
						<p class="text-[12.5px] text-fg-muted">
							Version {placed.version}. Changing the widget changes every dashboard and page that
							places it.
						</p>
						<a
							href={resolve('/(app)/widgets/[id]', { id: placed.id })}
							class="inline-flex items-center gap-1 text-[13px] font-semibold text-accent hover:underline"
						>
							<ExternalLink size={13} /> Open in the Widget Designer
						</a>
					{/if}
				</section>
			{:else if cell.inline}
				<section class="flex flex-col gap-3">
					<Field label="Title" for="cell-title">
						<Input
							id="cell-title"
							disabled={readonly}
							maxlength={100}
							value={cell.title ?? ''}
							oninput={(e: Event) => (cell.title = (e.currentTarget as HTMLInputElement).value)}
						/>
					</Field>
				</section>
				<div class="flex border-b border-border" role="tablist" aria-label="Widget panels">
					{#each [['data', 'Data'], ['visual', 'Visual']] as [value, label] (value)}
						<button
							type="button"
							role="tab"
							aria-selected={tab === value}
							class="-mb-px border-b-2 px-3 py-2 text-[13px] font-semibold {tab === value
								? 'border-accent text-fg'
								: 'border-transparent text-fg-muted hover:text-fg'}"
							onclick={() => (tab = value as 'data' | 'visual')}
						>
							{label}
						</button>
					{/each}
				</div>
				{#if tab === 'data'}
					<DataPanel bind:spec={cell.inline} {sources} {readonly} />
				{:else}
					<VisualPanel bind:spec={cell.inline} {readonly} {portalSources} />
				{/if}
			{/if}
		</div>
	</div>
</div>

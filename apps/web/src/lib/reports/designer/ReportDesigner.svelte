<!--
	The report designer: the report's blocks on a canvas (Design), the
	template they compile to (Code) or the pages themselves (Preview), and a
	side panel for what's selected: a block's settings, the block picker after
	a +, or, with nothing selected, the page's `overview`.
-->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import { Code, Eye, PencilRuler, RefreshCw } from '@lucide/svelte';
	import { Button, CodeEditor, type SelectOption } from '@usehuxley/ui';
	import { newBlock, type Block, type BlockType, type Mode } from '../blocks.ts';
	import BlockList from './BlockList.svelte';
	import BlockPanel from './BlockPanel.svelte';
	import BlockPicker from './BlockPicker.svelte';

	let {
		blocks = $bindable(),
		template = $bindable(),
		mode = $bindable('design'),
		readonly = false,
		inBlock = false,
		blockKeys,
		sources,
		preview,
		onrefresh,
		ontocode,
		overview
	}: {
		/** The designer's blocks (none: the report is a hand-written template). */
		blocks: Block[] | null;
		/** The hand-written template (code mode). */
		template: string | null;
		mode?: Mode;
		readonly?: boolean;
		/** Designing a report block. */
		inBlock?: boolean;
		blockKeys: SelectOption[];
		sources: string[];
		/** The last preview: its pages and compiled template, or what's wrong. */
		preview: { pages: string[]; template: string; problem: string; loading: boolean };
		/** Renders the preview again. */
		onrefresh: () => void;
		/** Turns the blocks into a hand-written template. */
		ontocode?: () => void;
		overview: Snippet;
	} = $props();

	let selected = $state<Block | null>(null);
	let picking = $state<{ list: Block[]; at: number; top: boolean } | null>(null);
	let problems = new Map<Block, string>();

	function add(type: BlockType) {
		if (!picking) return;
		const block = newBlock(type);
		picking.list.splice(picking.at, 0, block);
		selected = picking.list[picking.at];
		picking = null;
	}

	/** The list holding `target`, searched from `list`. */
	function parentOf(list: Block[], target: Block): Block[] | null {
		if (list.includes(target)) return list;
		for (const b of list) {
			const inner =
				b.type === 'columns'
					? b.columns.map((c) => c.blocks ?? [])
					: 'blocks' in b && Array.isArray(b.blocks)
						? [b.blocks]
						: [];
			for (const l of inner) {
				const found = parentOf(l, target);
				if (found) return found;
			}
		}
		return null;
	}

	function remove() {
		if (!selected || !blocks) return;
		const list = parentOf(blocks, selected);
		if (list) list.splice(list.indexOf(selected), 1);
		selected = null;
	}

	function onkeydown(e: KeyboardEvent) {
		if (e.key !== 'Escape' || (selected === null && picking === null)) return;
		const target = e.target as HTMLElement | null;
		if (target?.closest('input, textarea, select, [role="dialog"], .cm-editor')) return;
		selected = null;
		picking = null;
	}

	$effect(() => {
		if (mode !== 'design') {
			selected = null;
			picking = null;
		}
	});
	$effect(() => {
		if (mode === 'code' || mode === 'preview') onrefresh();
	});

	const MODES = [
		{ value: 'design', label: 'Design', Icon: PencilRuler },
		{ value: 'code', label: 'Code', Icon: Code },
		{ value: 'preview', label: 'Preview', Icon: Eye }
	] as const;
	const svgSrc = (svg: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
</script>

<svelte:window {onkeydown} />

<div
	class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
>
	<div class="relative h-[62vh] min-h-[24rem] min-w-0 lg:h-auto lg:min-h-0">
		<div
			class="report-canvas absolute inset-0 overflow-y-auto bg-surface-sunken"
			role="region"
			aria-label="Report designer"
		>
			<div
				class="pointer-events-none sticky top-0 z-20 flex justify-end gap-2 px-3 pt-3 [&>*]:pointer-events-auto"
			>
				{#if mode !== 'design'}
					<Button variant="secondary" size="sm" onclick={onrefresh} disabled={preview.loading}>
						<RefreshCw size={14} /> Refresh
					</Button>
				{/if}
				<div
					class="flex overflow-hidden rounded-control border border-border bg-surface shadow-sm"
					role="radiogroup"
					aria-label="Canvas"
				>
					{#each MODES as option (option.value)}
						<button
							type="button"
							role="radio"
							aria-checked={mode === option.value}
							disabled={option.value === 'design' && blocks === null}
							class="flex h-8 items-center gap-1.5 px-2.5 text-[12.5px] font-semibold disabled:opacity-40 {mode ===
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

			<div class="mx-auto mt-3 w-full max-w-3xl px-4 pb-16 sm:px-6">
				{#if mode === 'design' && blocks}
					<div class="rounded-card border border-border bg-surface p-4 pl-7 shadow-sm">
						{#if blocks.length === 0}
							<p class="mb-2 text-sm text-fg-muted">
								An empty page. Add a heading, text, a table or a chart.
							</p>
						{/if}
						<BlockList
							{blocks}
							bind:selected
							bind:picking
							{readonly}
							{problems}
							top
							label="Report blocks"
						/>
					</div>
				{:else if mode === 'code'}
					<div class="flex flex-col gap-2">
						{#if blocks !== null}
							<div
								class="flex flex-wrap items-center gap-3 rounded-card border border-border bg-surface px-3 py-2 text-[13px] text-fg-muted"
							>
								<span class="min-w-0 flex-1">
									The template the blocks make: report markup with minijinja. Read-only while you
									design with blocks.
								</span>
								{#if ontocode && !readonly}
									<Button variant="secondary" size="sm" onclick={ontocode}>Edit as Code</Button>
								{/if}
							</div>
							<CodeEditor
								label="Compiled template"
								language="jinja"
								value={preview.template}
								lines={32}
								readonly
							/>
						{:else if template !== null}
							<CodeEditor
								id="template"
								label="Template"
								language="jinja"
								lines={36}
								{readonly}
								bind:value={template}
							/>
						{/if}
						{#if preview.problem}
							<p class="rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">
								{preview.problem}
							</p>
						{/if}
					</div>
				{:else}
					<div class="flex flex-col items-center gap-4" aria-label="Report preview" role="group">
						{#if preview.problem}
							<p
								class="w-full rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg"
								role="alert"
							>
								{preview.problem}
							</p>
						{:else if preview.loading && preview.pages.length === 0}
							<p class="text-sm text-fg-muted">Rendering…</p>
						{/if}
						{#each preview.pages as page, i (i)}
							<img
								src={svgSrc(page)}
								alt="Page {i + 1}"
								class="w-full max-w-[42rem] border border-border bg-white shadow-sm"
							/>
						{/each}
					</div>
				{/if}
			</div>
		</div>
	</div>
	<aside
		class="flex min-h-0 flex-col border-t border-border bg-surface lg:border-t-0 lg:border-l"
		aria-label="Side panel"
	>
		{#if picking && !readonly}
			<BlockPicker top={picking.top} {inBlock} onpick={add} oncancel={() => (picking = null)} />
		{:else if selected}
			{#key selected}
				<BlockPanel
					bind:block={selected}
					problem={problems.get(selected)}
					{readonly}
					{blockKeys}
					{sources}
					onclose={() => (selected = null)}
					onremove={remove}
				/>
			{/key}
		{:else}
			{@render overview()}
		{/if}
	</aside>
</div>

<style>
	.report-canvas {
		background-image: radial-gradient(var(--color-border) 1px, transparent 1px);
		background-size: 20px 20px;
	}
</style>

<!--
	One list of blocks on the report designer's canvas: a card per block (a
	section, columns, header or footer shows its own lists inside), a + between
	cards to add one there, and tools to move, duplicate and remove. Cards can
	be dragged within their list.
-->
<script lang="ts">
	import { ArrowDown, ArrowUp, Copy, GripVertical, Plus, Trash2 } from '@lucide/svelte';
	import { blockInfo, childLists, copyBlock, moveIn, summary, type Block } from '../blocks.ts';
	import BlockList from './BlockList.svelte';

	let {
		blocks,
		selected = $bindable(null),
		picking = $bindable(null),
		readonly = false,
		top = false,
		label = 'Blocks',
		problems
	}: {
		blocks: Block[];
		selected?: Block | null;
		/** Where the block picker adds: a list and a gap in it. */
		picking?: { list: Block[]; at: number; top: boolean } | null;
		readonly?: boolean;
		/** The report's own list (headers and footers may go here). */
		top?: boolean;
		label?: string;
		/** Problems by block. */
		problems: Map<Block, string>;
	} = $props();

	let dragging = $state<number | null>(null);
	let dropGap = $state<number | null>(null);
	let noop = $derived(
		dragging === null || dropGap === null || dropGap === dragging || dropGap === dragging + 1
	);

	function pick(at: number) {
		selected = null;
		picking = { list: blocks, at, top };
	}
	function move(i: number, gap: number) {
		selected = blocks[moveIn(blocks, i, gap)];
	}
	function duplicate(i: number) {
		blocks.splice(i + 1, 0, copyBlock(blocks[i]));
		selected = blocks[i + 1];
	}
	function remove(i: number) {
		blocks.splice(i, 1);
		selected = null;
	}
	function over(e: DragEvent, i: number) {
		if (dragging === null) return;
		e.preventDefault();
		e.stopPropagation();
		const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
		dropGap = e.clientY < box.top + box.height / 2 ? i : i + 1;
	}
	function drop(e: DragEvent) {
		e.preventDefault();
		e.stopPropagation();
		if (dragging !== null && dropGap !== null && !noop) move(dragging, dropGap);
		dragging = null;
		dropGap = null;
	}
	const isPicking = (at: number) => picking?.list === blocks && picking.at === at;
	const tool =
		'grid size-7 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent';
</script>

<ol class="flex flex-col" aria-label={label}>
	{#each blocks as block, i (block)}
		{@const info = blockInfo(block.type)}
		{@const problem = problems.get(block)}
		{#if !readonly}{@render gap(i)}{/if}
		<li
			class="group relative rounded-card border bg-surface px-3 py-2.5 transition-colors {selected ===
			block
				? 'border-accent ring-1 ring-accent'
				: problem
					? 'border-warning/60'
					: 'border-border hover:border-border-strong'} {dragging === i ? 'opacity-40' : ''}"
			draggable={!readonly}
			ondragstart={(e) => {
				e.stopPropagation();
				dragging = i;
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
			{#if !noop && dropGap === i + 1 && i === blocks.length - 1}
				<span class="absolute right-2 -bottom-[3px] left-2 h-[3px] rounded bg-accent"></span>
			{/if}
			<!-- Selects the block: over the card, under its tools and inner lists. -->
			<button
				type="button"
				class="absolute inset-0 z-0 rounded-card focus-visible:outline-2 focus-visible:outline-accent"
				aria-label="Block {info.label}: {summary(block)}"
				aria-pressed={selected === block}
				onclick={() => {
					picking = null;
					selected = block;
				}}
			></button>
			<div class="pointer-events-none relative z-[1] flex min-w-0 items-center gap-2.5 pr-28">
				<span class="grid size-7 shrink-0 place-items-center rounded-control {info.tone}">
					<info.icon size={15} />
				</span>
				<span class="min-w-0">
					<span class="block text-[13px] font-semibold text-fg">{info.label}</span>
					<span class="block truncate text-[12px] text-fg-muted">{summary(block)}</span>
				</span>
			</div>
			{#if problem}<p class="relative z-[1] mt-1 text-xs text-warning">{problem}</p>{/if}
			{#each childLists(block) as child, c (c)}
				<div class="relative z-[1] mt-2 rounded-control border border-dashed border-border p-2">
					{#if child.label}
						<p class="mb-1 text-[11px] font-semibold text-fg-subtle uppercase">{child.label}</p>
					{/if}
					<BlockList
						blocks={child.blocks}
						bind:selected
						bind:picking
						{readonly}
						{problems}
						label={`${info.label} ${child.label}`.trim()}
					/>
				</div>
			{/each}
			{#if !readonly}
				<span
					class="absolute top-2.5 -left-[22px] z-10 hidden cursor-grab text-fg-subtle group-hover:block"
					aria-hidden="true"
					title="Drag to move"
				>
					<GripVertical size={16} />
				</span>
				<span
					class="absolute top-2 right-2 z-10 items-center gap-0.5 rounded-control border border-border bg-surface p-0.5 shadow-sm {selected ===
					block
						? 'flex'
						: 'hidden group-focus-within:flex group-hover:flex'}"
					role="toolbar"
					aria-label="{info.label} tools"
				>
					<button
						type="button"
						class={tool}
						aria-label="Move up"
						title="Move up"
						disabled={i === 0}
						onclick={() => move(i, i - 1)}
					>
						<ArrowUp size={14} />
					</button>
					<button
						type="button"
						class={tool}
						aria-label="Move down"
						title="Move down"
						disabled={i === blocks.length - 1}
						onclick={() => move(i, i + 2)}
					>
						<ArrowDown size={14} />
					</button>
					<button
						type="button"
						class={tool}
						aria-label="Duplicate"
						title="Duplicate"
						onclick={() => duplicate(i)}
					>
						<Copy size={14} />
					</button>
					<button
						type="button"
						class="{tool} hover:text-danger"
						aria-label="Remove block"
						title="Remove"
						onclick={() => remove(i)}
					>
						<Trash2 size={14} />
					</button>
				</span>
			{/if}
		</li>
	{/each}
	{#if !readonly}
		<li class="mt-1.5">
			<button
				type="button"
				class="flex w-full items-center justify-center gap-1.5 rounded-card border border-dashed py-2 text-[13px] font-semibold {isPicking(
					blocks.length
				)
					? 'border-accent bg-accent-soft/40 text-accent'
					: 'border-border-strong text-fg-muted hover:border-accent hover:text-accent'}"
				aria-label="Add a block{top ? '' : ` to ${label}`}"
				aria-pressed={isPicking(blocks.length)}
				onclick={() => pick(blocks.length)}
			>
				<Plus size={14} /> Add a Block
			</button>
		</li>
	{/if}
</ol>

{#snippet gap(at: number)}
	<li class="group/gap relative flex h-3 items-center justify-center">
		<span
			class="absolute right-3 left-3 h-px {isPicking(at)
				? 'bg-accent'
				: 'bg-transparent group-hover/gap:bg-border'}"
		></span>
		<button
			type="button"
			class="relative z-10 grid size-5 place-items-center rounded-full border shadow-sm transition-opacity {isPicking(
				at
			)
				? 'border-accent bg-accent text-white opacity-100'
				: 'border-border bg-surface text-fg-muted opacity-0 group-hover/gap:opacity-100 hover:border-accent hover:bg-accent hover:text-white focus-visible:opacity-100'}"
			aria-label="Add a block here"
			title="Add a block here"
			onclick={() => pick(at)}
		>
			<Plus size={12} />
		</button>
	</li>
{/snippet}

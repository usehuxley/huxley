<!-- Which rows a table shows, and the way to the rest. Hidden when they all fit. -->
<script lang="ts">
	import { ChevronLeft, ChevronRight } from '@lucide/svelte';
	import { PAGE_SIZES, type TableState } from '../table.svelte';

	let { view, noun = 'rows' }: { view: TableState; noun?: string } = $props();
	let needed = $derived(
		view.total > (view.setPageSize ? Math.min(...PAGE_SIZES) : view.pageSize) || view.page > 1
	);
	let first = $derived((view.page - 1) * view.pageSize + 1);
	let last = $derived(Math.min(view.page * view.pageSize, view.total));
	let sizes = $derived([...new Set([...PAGE_SIZES, view.pageSize])].sort((a, b) => a - b));
	const STEP =
		'inline-flex size-7 items-center justify-center rounded-control border border-border text-fg hover:bg-surface-sunken disabled:pointer-events-none disabled:opacity-40';
</script>

{#if needed}
	<nav
		class="flex flex-wrap items-center justify-end gap-x-4 gap-y-2 border-t border-border px-2.5 py-2 text-[12.5px] text-fg-muted tabular-nums"
		aria-label="Pages"
	>
		<span class="mr-auto" aria-live="polite">
			{first.toLocaleString()}–{last.toLocaleString()} of {view.total.toLocaleString()}{view.capped
				? '+'
				: ''}
			{noun}
		</span>
		{#if view.setPageSize}
			<label class="flex items-center gap-1.5">
				Rows per page
				<select
					class="h-7 rounded-control border border-border bg-surface px-1.5 text-fg"
					value={view.pageSize}
					onchange={(e) => view.setPageSize?.(Number(e.currentTarget.value))}
				>
					{#each sizes as size (size)}<option value={size}>{size}</option>{/each}
				</select>
			</label>
		{/if}
		<span class="flex items-center gap-1.5">
			<button
				type="button"
				class={STEP}
				aria-label="Previous Page"
				disabled={view.page <= 1}
				onclick={() => view.goTo(view.page - 1)}
			>
				<ChevronLeft size={15} aria-hidden="true" />
			</button>
			Page {view.page} of {view.pages}
			<button
				type="button"
				class={STEP}
				aria-label="Next Page"
				disabled={view.page >= view.pages}
				onclick={() => view.goTo(view.page + 1)}
			>
				<ChevronRight size={15} aria-hidden="true" />
			</button>
		</span>
	</nav>
{/if}

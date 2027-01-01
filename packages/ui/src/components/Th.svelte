<!-- A column's heading: a button that sorts by it when it has a `sort` key. -->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLThAttributes } from 'svelte/elements';
	import { ArrowDown, ArrowUp, ChevronsUpDown } from '@lucide/svelte';
	import { useTable } from '../table.svelte';

	type Props = Omit<HTMLThAttributes, 'align'> & {
		sort?: string;
		align?: 'left' | 'right' | 'center';
		children?: Snippet;
	};
	let { sort, align = 'left', class: extra = '', children, ...rest }: Props = $props();
	const table = useTable();
	// The heading is "Status", its button "Sort by Status": a list often has a
	// Status filter too.
	const id = $props.id();
	let view = $derived(sort ? table?.() : undefined);
	let active = $derived(view !== undefined && view.sortKey === sort);
	let Icon = $derived(!active ? ChevronsUpDown : view?.direction === 'asc' ? ArrowUp : ArrowDown);
</script>

<th
	scope="col"
	class="{align === 'right' ? 'text-right' : align === 'center' ? 'text-center' : ''} {extra}"
	aria-sort={view
		? active
			? view.direction === 'asc'
				? 'ascending'
				: 'descending'
			: 'none'
		: undefined}
	aria-labelledby={view ? id : undefined}
	{...rest}
>
	{#if view && sort}
		<button
			type="button"
			aria-labelledby="{id}-by {id}"
			class="group/sort inline-flex items-center align-middle gap-1 rounded-[3px] uppercase hover:text-fg {active
				? 'text-fg'
				: ''} {align === 'right' ? 'flex-row-reverse' : ''}"
			onclick={() => view.toggle(sort)}
		>
			<span hidden id="{id}-by">Sort by</span>
			<span {id}>{@render children?.()}</span>
			<Icon
				size={12}
				aria-hidden="true"
				class={active
					? 'text-accent'
					: 'opacity-0 group-hover/sort:opacity-100 group-focus-visible/sort:opacity-100'}
			/>
		</button>
	{:else}
		{@render children?.()}
	{/if}
</th>

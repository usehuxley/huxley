<!--
	A searchable list in the style of the engine lists (ItemList), for things
	that don't live in folders: a title and summary, buttons, search and the
	page's own filters, and a table whose first column is each row's name,
	linking to where it opens.
-->
<script lang="ts" module>
	/** A column after the name: its heading, and how it's aligned. */
	export type SimpleColumn = { label: string; align?: 'right' };
</script>

<script lang="ts" generics="T extends { id: string; name: string }">
	import type { Snippet } from 'svelte';
	import { EmptyState } from '@usehuxley/ui';
	import { Search } from '@lucide/svelte';

	interface Props {
		title: string;
		/** What the rows are, for search and empty text, e.g. `dashboards`. */
		noun: string;
		items: T[];
		/** Where an item opens. */
		href: (item: T) => string;
		/** Open the link as a download (a file, not a page). */
		download?: (item: T) => boolean;
		/** What search looks through, besides the name. */
		searchText?: (item: T) => string;
		/** The page's own filters, and whether any is set. */
		filters?: Snippet;
		filtering?: boolean;
		matches?: (item: T) => boolean;
		onClearFilters?: () => void;
		/** The column heading for the name. */
		nameLabel?: string;
		columns: SimpleColumn[];
		cells: Snippet<[T]>;
		/** Before the name, e.g. an icon. */
		icon?: Snippet<[T]>;
		/** After an item's name, e.g. a "Built-In" chip. */
		badges?: Snippet<[T]>;
		/** The last cell, e.g. a download button. */
		rowActions?: Snippet<[T]>;
		summary: Snippet<[T[]]>;
		/** Buttons by the title. */
		actions?: Snippet;
		/** Above the list, e.g. things waiting for approval. */
		above?: Snippet;
		emptyIcon: Snippet;
		emptyDescription: string;
	}

	let {
		title,
		noun,
		items,
		href,
		download = () => false,
		searchText = () => '',
		filters,
		filtering = false,
		matches = () => true,
		onClearFilters,
		nameLabel = 'Name',
		columns,
		cells,
		icon,
		badges,
		rowActions,
		summary,
		actions,
		above,
		emptyIcon,
		emptyDescription
	}: Props = $props();

	let query = $state('');
	let anyFilter = $derived(query.trim() !== '' || filtering);
	function found(item: T): boolean {
		const q = query.trim().toLowerCase();
		if (q && ![item.name, searchText(item)].join(' ').toLowerCase().includes(q)) return false;
		return matches(item);
	}
	let shown = $derived(items.filter(found).toSorted((a, b) => a.name.localeCompare(b.name)));
	function clearFilters() {
		query = '';
		onClearFilters?.();
	}
</script>

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-3">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{title}</h1>
			<div class="mt-1 text-[13.5px] text-fg-subtle">{@render summary(items)}</div>
		</div>
		<div class="ml-auto flex flex-wrap items-center gap-2">{@render actions?.()}</div>
	</div>

	{@render above?.()}

	<div class="mb-2.5 flex flex-wrap items-center gap-2">
		<label
			class="inline-flex h-[30px] w-64 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
		>
			<Search size={15} aria-hidden="true" />
			<input
				class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
				placeholder="Search {noun}"
				aria-label="Search {noun}"
				autocomplete="off"
				bind:value={query}
			/>
		</label>
		{@render filters?.()}
		{#if anyFilter}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
	</div>
	{#if anyFilter}
		<p class="mb-2.5 text-[12.5px] text-fg-subtle">
			{shown.length}
			{shown.length === 1 ? 'match' : 'matches'}.
		</p>
	{/if}

	<div class="overflow-x-auto rounded-card border border-border bg-surface">
		{#if items.length === 0}
			<EmptyState title="No {noun} yet" description={emptyDescription} icon={emptyIcon} />
		{:else}
			<table class="w-full min-w-[720px] border-collapse text-sm" aria-label={title}>
				<thead>
					<tr>
						<th
							class="border-b border-border px-3 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle"
						>
							{nameLabel}
						</th>
						{#each columns as c (c.label)}
							<th
								class="border-b border-border px-2.5 py-2 text-xs font-bold whitespace-nowrap text-fg-subtle {c.align ===
								'right'
									? 'text-right'
									: 'text-left'}"
							>
								{c.label}
							</th>
						{/each}
						{#if rowActions}
							<th class="w-10 border-b border-border px-1.5 py-2">
								<span class="sr-only">Actions</span>
							</th>
						{/if}
					</tr>
				</thead>
				<tbody>
					{#each shown as item (item.id)}
						<tr class="h-[46px] border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-3">
								<span class="flex items-center gap-2">
									{@render icon?.(item)}
									<!-- eslint-disable svelte/no-navigation-without-resolve -- the page resolves its links -->
									{#if download(item)}
										<a
											href={href(item)}
											class="font-semibold text-fg hover:text-accent hover:underline"
											data-sveltekit-reload
											download
										>
											{item.name}
										</a>
									{:else}
										<a
											href={href(item)}
											class="font-semibold text-fg hover:text-accent hover:underline"
										>
											{item.name}
										</a>
									{/if}
									<!-- eslint-enable svelte/no-navigation-without-resolve -->
									{@render badges?.(item)}
								</span>
							</td>
							{@render cells(item)}
							{#if rowActions}
								<td class="px-1.5 text-right whitespace-nowrap">{@render rowActions(item)}</td>
							{/if}
						</tr>
					{:else}
						<tr>
							<td
								colspan={columns.length + (rowActions ? 2 : 1)}
								class="px-3 py-6 text-center text-fg-muted"
							>
								No {noun} match.
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
	</div>
</div>

<script lang="ts" module>
	import type { Component } from 'svelte';

	export type FilterOption = {
		value: string;
		label: string;
		/** How many items it would show. */
		count?: number;
		icon?: Component<{ size?: number }>;
	};
</script>

<script lang="ts">
	import { Popover } from 'bits-ui';
	import type { Snippet } from 'svelte';

	/**
	 * A list filter: a pill (dashed until something's chosen) that opens a
	 * checklist. Shows what's chosen in the pill, e.g. "Tags: Billing".
	 * With `single`, one option at most: picking one replaces the last
	 * and closes the menu, and picking it again clears it (for filters
	 * the server applies, which take one value).
	 */
	type Props = {
		label: string;
		options: FilterOption[];
		/** The chosen values. */
		selected?: string[];
		icon?: Component<{ size?: number }>;
		/** Instead of an option's plain label, e.g. a tag chip. */
		item?: Snippet<[FilterOption]>;
		/** One option at most. */
		single?: boolean;
		/** After the person changes what's chosen. */
		onchange?: (selected: string[]) => void;
	};

	let {
		label,
		options,
		selected = $bindable([]),
		icon: Icon,
		item,
		single = false,
		onchange
	}: Props = $props();
	let open = $state(false);
	let chosenLabels = $derived(
		options.filter((o) => selected.includes(o.value)).map((o) => o.label)
	);

	function toggle(value: string) {
		if (single) {
			selected = selected.includes(value) ? [] : [value];
			open = false;
		} else {
			selected = selected.includes(value)
				? selected.filter((v) => v !== value)
				: [...selected, value];
		}
		onchange?.(selected);
	}
</script>

<Popover.Root bind:open>
	<Popover.Trigger
		class="inline-flex h-[30px] max-w-72 items-center gap-1.5 rounded-full border px-3 text-[12.5px] font-semibold text-fg-muted hover:text-fg {selected.length
			? 'border-solid border-border-strong bg-surface'
			: 'border-dashed border-border-strong'}"
	>
		{#if Icon}<Icon size={14} />{/if}
		<span class="truncate">
			{selected.length ? `${label}: ${chosenLabels.join(', ')}` : label}
		</span>
	</Popover.Trigger>
	<Popover.Portal>
		<Popover.Content
			align="start"
			sideOffset={6}
			class="z-50 max-h-80 min-w-60 overflow-y-auto rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay"
			aria-label="Filter by {label.toLowerCase()}"
		>
			{#each options as option (option.value)}
				<label
					class="flex cursor-pointer items-center gap-2.5 rounded-control px-2 py-1.5 text-[13px] text-fg hover:bg-surface-sunken"
				>
					<input
						type="checkbox"
						class="size-4 accent-accent"
						checked={selected.includes(option.value)}
						onchange={() => toggle(option.value)}
					/>
					{#if item}
						{@render item(option)}
					{:else}
						{#if option.icon}<span class="text-fg-subtle"><option.icon size={14} /></span>{/if}
						<span>{option.label}</span>
					{/if}
					{#if option.count !== undefined}
						<span class="ml-auto font-mono text-xs text-fg-subtle">{option.count}</span>
					{/if}
				</label>
			{:else}
				<p class="px-2 py-1.5 text-[13px] text-fg-subtle">Nothing to filter by.</p>
			{/each}
		</Popover.Content>
	</Popover.Portal>
</Popover.Root>

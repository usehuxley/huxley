<script lang="ts" module>
	import type { Component } from 'svelte';

	/** A named range, e.g. "Last Month". Dates are `YYYY-MM-DD`. */
	export type DateRangePreset = { label: string; from: string; to: string };
</script>

<script lang="ts">
	import { Popover } from 'bits-ui';

	/**
	 * A list filter for a range of days, beside the FilterMenus and in their
	 * style: a pill (dashed until a range is chosen) that opens the presets
	 * and a From and To date. Picking a preset applies it and closes; a date
	 * applies once it's a whole date. Dates are `YYYY-MM-DD`.
	 */
	type Props = {
		label: string;
		from?: string;
		to?: string;
		presets?: DateRangePreset[];
		icon?: Component<{ size?: number }>;
		/** Offer to clear the range (off where the list always has one). */
		clearable?: boolean;
		/** After the person changes the range (blank for an open end). */
		onchange?: (from: string, to: string) => void;
	};

	let {
		label,
		from = '',
		to = '',
		presets = [],
		icon: Icon,
		clearable = true,
		onchange
	}: Props = $props();
	let open = $state(false);
	const DAY = /^\d{4}-\d{2}-\d{2}$/;
	let preset = $derived(presets.find((p) => p.from === from && p.to === to));
	let chosen = $derived(
		preset
			? preset.label
			: from && to
				? `${from} to ${to}`
				: from
					? `from ${from}`
					: to
						? `to ${to}`
						: ''
	);

	function pick(p: DateRangePreset) {
		open = false;
		onchange?.(p.from, p.to);
	}

	// A start after the end (or an end before the start) moves the other end
	// to it, so the range stays whole.
	function typed(which: 'from' | 'to', value: string) {
		if (value && !DAY.test(value)) return;
		if (which === 'from') onchange?.(value, value && to && to < value ? value : to);
		else onchange?.(value && from && from > value ? value : from, value);
	}
</script>

<Popover.Root bind:open>
	<Popover.Trigger
		class="inline-flex h-[30px] max-w-80 items-center gap-1.5 rounded-full border px-3 text-[12.5px] font-semibold text-fg-muted hover:text-fg {chosen
			? 'border-solid border-border-strong bg-surface'
			: 'border-dashed border-border-strong'}"
	>
		{#if Icon}<Icon size={14} />{/if}
		<span class="truncate">{chosen ? `${label}: ${chosen}` : label}</span>
	</Popover.Trigger>
	<Popover.Portal>
		<Popover.Content
			align="start"
			sideOffset={6}
			class="z-50 w-64 rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay"
			aria-label="Filter by {label.toLowerCase()}"
		>
			{#each presets as p (p.label)}
				<label
					class="flex cursor-pointer items-center gap-2.5 rounded-control px-2 py-1.5 text-[13px] text-fg hover:bg-surface-sunken"
				>
					<input
						type="checkbox"
						class="size-4 accent-accent"
						checked={preset === p}
						onchange={() => pick(p)}
					/>
					<span>{p.label}</span>
				</label>
			{/each}
			<div
				class="flex flex-col gap-2 px-2 py-2 {presets.length ? 'mt-1 border-t border-border' : ''}"
			>
				<label class="flex items-center justify-between gap-2 text-[13px] text-fg">
					From
					<input
						type="date"
						class="h-8 w-36 rounded-control border border-border-strong bg-surface px-2 text-[13px] text-fg"
						value={from}
						onchange={(e) => typed('from', e.currentTarget.value)}
					/>
				</label>
				<label class="flex items-center justify-between gap-2 text-[13px] text-fg">
					To
					<input
						type="date"
						class="h-8 w-36 rounded-control border border-border-strong bg-surface px-2 text-[13px] text-fg"
						value={to}
						onchange={(e) => typed('to', e.currentTarget.value)}
					/>
				</label>
				{#if clearable && (from || to)}
					<button
						type="button"
						class="self-start text-[13px] font-semibold text-accent hover:underline"
						onclick={() => {
							open = false;
							onchange?.('', '');
						}}
					>
						Clear
					</button>
				{/if}
			</div>
		</Popover.Content>
	</Popover.Portal>
</Popover.Root>

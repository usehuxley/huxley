<!--
	The editor's side panel: a header (what's selected), a body that scrolls,
	and an optional footer that stays in view.
-->
<script lang="ts">
	import { X } from '@lucide/svelte';
	import type { Component, Snippet } from 'svelte';

	let {
		icon: Icon,
		tone = 'accent',
		kicker,
		title,
		description,
		label,
		onclose,
		children,
		footer
	}: {
		icon?: Component<{ size?: number }>;
		/** The icon's colours, like the canvas cards. */
		tone?: 'accent' | 'warning' | 'danger';
		/** A small line above the title, e.g. the step's type. */
		kicker: string;
		title: string;
		description?: string;
		/** The body's accessible name. */
		label?: string;
		onclose?: () => void;
		children: Snippet;
		footer?: Snippet;
	} = $props();
</script>

<div class="flex min-h-0 flex-1 flex-col" role={label ? 'group' : undefined} aria-label={label}>
	<div class="flex items-start gap-3 border-b border-border px-[18px] pt-4 pb-3.5">
		{#if Icon}
			<span
				class="grid size-9 shrink-0 place-items-center rounded-control {tone === 'warning'
					? 'bg-warning/15 text-warning'
					: tone === 'danger'
						? 'bg-danger/10 text-danger'
						: 'bg-accent-soft text-accent'}"
			>
				<Icon size={18} />
			</span>
		{/if}
		<div class="min-w-0 flex-1">
			<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">{kicker}</p>
			<h2 class="text-[17px] leading-tight font-extrabold tracking-tight break-words text-fg">
				{title}
			</h2>
			{#if description}<p class="mt-0.5 text-[12.5px] text-fg-muted">{description}</p>{/if}
		</div>
		{#if onclose}
			<button
				type="button"
				class="-mt-1 -mr-2 grid size-8 shrink-0 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
				aria-label="Close"
				onclick={onclose}
			>
				<X size={16} />
			</button>
		{/if}
	</div>
	<div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-[18px] pt-4 pb-5">
		{@render children()}
	</div>
	{#if footer}
		<div class="flex items-center gap-1.5 border-t border-border px-[18px] py-2.5">
			{@render footer()}
		</div>
	{/if}
</div>

<!--
	A library editor's top bar, like the workflow editor's: the breadcrumb
	(section, then folders), the name with a pencil to rename it, the key and
	pills (`badges`), the tags; then the page's buttons (`actions`) and a …
	menu (`menu`, whose items get `close` to shut it).
-->
<script lang="ts">
	import { ChevronRight, Ellipsis, Pencil } from '@lucide/svelte';
	import { Popover } from 'bits-ui';
	import type { Snippet } from 'svelte';

	let {
		section,
		sectionHref,
		crumbs,
		name,
		itemKey,
		renameLabel,
		onrename,
		badges,
		tags,
		actions,
		menu
	}: {
		/** e.g. Scripts. */
		section: string;
		sectionHref: string;
		/** Its folders, outermost first. */
		crumbs: { id: string; name: string }[];
		name: string;
		itemKey: string;
		/** The pencil's accessible name, e.g. "Rename or describe the script". */
		renameLabel: string;
		/** Opens the rename dialog; none: no pencil. */
		onrename?: () => void;
		badges?: Snippet;
		tags?: Snippet;
		actions: Snippet;
		menu?: Snippet<[() => void]>;
	} = $props();

	let moreOpen = $state(false);
	const crumbClass =
		'rounded px-1 py-0.5 font-semibold text-fg-subtle hover:bg-surface-sunken hover:text-accent';
</script>

<header
	class="flex flex-wrap items-center gap-x-5 gap-y-3 border-b border-border bg-surface px-4 pt-2.5 pb-3 md:px-[18px]"
>
	<div class="min-w-0 flex-[1_1_22rem]">
		<!-- The page resolves sectionHref. -->
		<!-- eslint-disable svelte/no-navigation-without-resolve -->
		<nav aria-label="Breadcrumb" class="flex flex-wrap items-center gap-0.5 text-[13px]">
			<a href={sectionHref} class={crumbClass}>{section}</a>
			{#each crumbs as crumb (crumb.id)}
				<ChevronRight size={13} class="text-fg-subtle" />
				<a href={`${sectionHref}?folder=${crumb.id}`} class={crumbClass}>{crumb.name}</a>
			{/each}
		</nav>
		<!-- eslint-enable svelte/no-navigation-without-resolve -->
		<div class="flex flex-wrap items-center gap-2">
			<h1 class="mr-0.5 text-[21px] leading-tight font-extrabold tracking-tight text-fg">
				{name}
			</h1>
			{#if onrename}
				<button
					type="button"
					class="grid size-7 place-items-center rounded-control text-fg-subtle hover:bg-surface-sunken hover:text-fg"
					aria-label={renameLabel}
					title="Name and description"
					onclick={onrename}
				>
					<Pencil size={14} />
				</button>
			{/if}
			<code class="rounded bg-surface-sunken px-1.5 py-0.5 font-mono text-xs text-fg">
				{itemKey}
			</code>
			{@render badges?.()}
			{@render tags?.()}
		</div>
	</div>
	<div class="flex flex-wrap items-center gap-2">
		{@render actions()}
		{#if menu}
			<Popover.Root bind:open={moreOpen}>
				<Popover.Trigger
					class="grid size-9 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
					aria-label="More"
				>
					<Ellipsis size={18} />
				</Popover.Trigger>
				<Popover.Portal>
					<Popover.Content
						align="end"
						sideOffset={6}
						class="z-50 flex min-w-60 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay"
					>
						{@render menu(() => (moreOpen = false))}
					</Popover.Content>
				</Popover.Portal>
			</Popover.Root>
		{/if}
	</div>
</header>

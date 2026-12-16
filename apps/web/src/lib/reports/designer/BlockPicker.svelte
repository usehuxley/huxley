<!--
	The side panel after a + on the report designer's canvas: what kind of
	block to add there. Page headers and footers only at the report's top.
-->
<script lang="ts">
	import { Plus } from '@lucide/svelte';
	import SidePanel from '#lib/workflows/editor/SidePanel.svelte';
	import { BLOCKS, type BlockType } from '../blocks.ts';

	let {
		top,
		inBlock = false,
		onpick,
		oncancel
	}: {
		/** Adding to the report's own list. */
		top: boolean;
		/** Designing a report block (which can't hold headers or footers). */
		inBlock?: boolean;
		onpick: (type: BlockType) => void;
		oncancel: () => void;
	} = $props();

	let choices = $derived(BLOCKS.filter((b) => !b.topOnly || (top && !inBlock)));
</script>

<SidePanel
	icon={Plus}
	kicker="Add a block"
	title="What goes here?"
	description={top ? 'On the page.' : 'Inside the block around it.'}
	label="Block types"
	onclose={oncancel}
>
	<ul class="flex flex-col gap-1">
		{#each choices as info (info.type)}
			<li>
				<button
					type="button"
					class="flex w-full items-center gap-3 rounded-control border border-border bg-surface px-2.5 py-2 text-left hover:border-accent hover:bg-accent-soft/30"
					onclick={() => onpick(info.type)}
				>
					<span class="grid size-8 shrink-0 place-items-center rounded-control {info.tone}">
						<info.icon size={16} />
					</span>
					<span class="min-w-0">
						<span class="block text-sm font-semibold text-fg">{info.label}</span>
						<span class="block text-xs text-fg-muted">{info.blurb}</span>
					</span>
				</button>
			</li>
		{/each}
	</ul>
</SidePanel>

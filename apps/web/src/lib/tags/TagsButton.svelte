<!--
	An engine item page's Tags button: opens a drawer to tick the item's tags
	on and off, and add one by name (a new tag, with tag:manage), as the
	lists' ⋮ → Tags does. Posts to the page's `tag` action (itemTagAction).
-->
<script lang="ts">
	import { Tag as TagIcon } from '@lucide/svelte';
	import { Button } from '@usehuxley/ui';
	import TagsDrawer from './TagsDrawer.svelte';

	type Tag = { id: string; name: string; color: string };

	let {
		tags,
		allTags,
		canEdit,
		canManageTags,
		noun
	}: {
		/** The tags on the item. */
		tags: Tag[];
		/** Every tag, to add from. */
		allTags: Tag[];
		canEdit: boolean;
		/** May make new tags. */
		canManageTags: boolean;
		/** e.g. "workflow", for "Added to this workflow." */
		noun: string;
	} = $props();

	let open = $state(false);
</script>

{#if canEdit || tags.length > 0}
	<Button
		variant="secondary"
		size="sm"
		onclick={() => (open = true)}
		aria-label="Tags{tags.length ? ` (${tags.length})` : ''}"
	>
		<TagIcon size={15} />
		Tags
		{#if tags.length}
			<span
				class="rounded-full bg-surface-sunken px-1.5 font-mono text-[11px] leading-4 text-fg-muted"
			>
				{tags.length}
			</span>
		{/if}
	</Button>
{/if}

<TagsDrawer bind:open {tags} {allTags} {canEdit} {canManageTags} {noun} />

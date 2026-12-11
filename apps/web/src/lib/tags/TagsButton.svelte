<!--
	An engine item page's Tags button: opens a drawer to tick the item's tags
	on and off, and add one by name (a new tag, with tag:manage), as the
	lists' ⋮ → Tags does. Posts to the page's `tag` action (itemTagAction).
-->
<script lang="ts">
	import { applyAction, deserialize } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import { page } from '$app/state';
	import { Tag as TagIcon } from '@lucide/svelte';
	import { Button, Drawer, Field, Input, toast } from '@usehuxley/ui';
	import TagChip from '#lib/lists/TagChip.svelte';
	import { TAG_TONES } from '#lib/lists/tags.ts';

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
	let newTag = $state('');
	let busy = $state(false);
	let on = $derived(new Set(tags.map((t) => t.id)));
	/** Read-only: just the item's own tags. */
	let listed = $derived(
		(canEdit ? allTags : tags).toSorted((a, b) => a.name.localeCompare(b.name))
	);

	async function post(fields: [string, string][]): Promise<boolean> {
		busy = true;
		try {
			const body = new FormData();
			for (const [k, v] of fields) body.append(k, v);
			const response = await fetch(`${page.url.pathname}?/tag`, {
				method: 'POST',
				body,
				headers: { 'x-sveltekit-action': 'true' }
			});
			const result = deserialize(await response.text());
			if (result.type === 'success') {
				await invalidateAll();
				return true;
			}
			if (result.type === 'failure') {
				const message = (result.data as { message?: string } | undefined)?.message;
				toast.push({ title: message ?? 'Could not change the tags.', tone: 'danger' });
			} else {
				await applyAction(result);
			}
			return false;
		} finally {
			busy = false;
		}
	}

	function toggle(tag: Tag) {
		void post([
			['tagId', tag.id],
			['untag', on.has(tag.id) ? 'true' : 'false']
		]);
	}

	async function add() {
		const name = newTag.trim();
		if (!name) return;
		const existing = allTags.find((t) => t.name.toLowerCase() === name.toLowerCase());
		if (!existing && !canManageTags) {
			toast.push({ title: `There's no tag named ${name}.`, tone: 'danger' });
			return;
		}
		const ok = await post(
			existing
				? [['tagId', existing.id]]
				: [
						['tagId', 'new'],
						['newTag', name],
						['newTagColor', TAG_TONES[allTags.length % TAG_TONES.length] ?? 'neutral']
					]
		);
		if (ok) newTag = '';
	}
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

<Drawer bind:open title="Tags" description={canEdit ? `On this ${noun}` : undefined}>
	<div class="flex flex-col">
		{#each listed as tag (tag.id)}
			<label
				class="flex items-center gap-2.5 rounded-control p-2 {canEdit
					? 'cursor-pointer hover:bg-surface-sunken'
					: ''}"
			>
				<input
					type="checkbox"
					class="size-4 accent-accent"
					checked={on.has(tag.id)}
					disabled={!canEdit || busy}
					onchange={() => toggle(tag)}
				/>
				<TagChip name={tag.name} tone={tag.color} />
			</label>
		{:else}
			<p class="text-sm text-fg-muted">No tags yet.</p>
		{/each}
	</div>
	{#if canEdit && (canManageTags || allTags.length)}
		<form
			class="flex flex-col gap-1"
			onsubmit={(e) => {
				e.preventDefault();
				void add();
			}}
		>
			<Field
				label={canManageTags ? 'New tag' : 'Add a tag by name'}
				for="item-new-tag"
				hint="Added to this {noun}."
			>
				<div class="flex gap-2">
					<Input
						id="item-new-tag"
						placeholder="e.g. Quarterly review"
						maxlength={50}
						bind:value={newTag}
					/>
					<Button type="submit" disabled={busy}>Add</Button>
				</div>
			</Field>
		</form>
	{/if}
	{#snippet footer()}
		<span class="ml-auto"></span>
		<Button variant="primary" onclick={() => (open = false)}>Done</Button>
	{/snippet}
</Drawer>

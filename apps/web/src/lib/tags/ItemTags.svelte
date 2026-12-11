<!--
	One record's tags, for its page's header: chips, and for those who may
	change the record, removing them and adding one in a dialog (or a new
	tag, with tag:manage). Posts to the page's `tag` action (itemTagAction).
-->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Plus, X } from '@lucide/svelte';
	import { Badge, Button, Dialog, Input, Select, toast, type BadgeTone } from '@usehuxley/ui';

	type Tag = { id: string; name: string; color: string };

	let {
		tags,
		allTags,
		canEdit,
		canManageTags,
		action = '?/tag',
		class: className = 'mt-3'
	}: {
		/** The tags on the record. */
		tags: Tag[];
		/** Every tag, to add from. */
		allTags: Tag[];
		canEdit: boolean;
		/** May make new tags. */
		canManageTags: boolean;
		action?: string;
		/** Spacing from what's above it (default: a gap below a heading). */
		class?: string;
	} = $props();

	let untagged = $derived(allTags.filter((t) => !tags.some((on) => on.id === t.id)));
	let options = $derived([
		...untagged.map((t) => ({ value: t.id, label: t.name })),
		...(canManageTags ? [{ value: 'new', label: 'New Tag…' }] : [])
	]);
	let canAdd = $derived(canEdit && options.length > 0);
	let adding = $state(false);
	let choice = $state('');
	const uid = $props.id();
	const formId = `add-tag-${uid}`;

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update({ reset: false, invalidateAll: true });
			if (result.type === 'success') {
				adding = false;
				choice = '';
			}
			const said: unknown =
				result.type === 'success'
					? result.data?.tagged
					: result.type === 'failure'
						? result.data?.message
						: undefined;
			if (typeof said === 'string') {
				toast.push({
					title: said,
					tone: result.type === 'success' ? 'success' : 'danger'
				});
			}
		};
	};
</script>

{#if tags.length > 0 || canAdd}
	<div class="flex flex-wrap items-center gap-2 {className}">
		<ul class="flex flex-wrap items-center gap-2" aria-label="Tags">
			{#each tags as tag (tag.id)}
				<li class="inline-flex items-center gap-1">
					<Badge tone={tag.color as BadgeTone}>{tag.name}</Badge>
					{#if canEdit}
						<!-- `untag`, not `remove`: a control named remove hides form.remove(). -->
						<form method="POST" {action} use:enhance={notify} class="inline-flex">
							<input type="hidden" name="tagId" value={tag.id} />
							<input type="hidden" name="untag" value="true" />
							<button
								type="submit"
								class="text-fg-subtle hover:text-fg"
								aria-label="Remove tag {tag.name}"
							>
								<X size={14} />
							</button>
						</form>
					{/if}
				</li>
			{/each}
		</ul>
		{#if canAdd}
			<Button type="button" size="sm" variant="ghost" onclick={() => (adding = true)}>
				<Plus size={14} />
				{tags.length === 0 ? 'Add a Tag' : 'Add Tag'}
			</Button>
		{/if}
	</div>
{/if}

<Dialog
	bind:open={adding}
	title="Add a tag"
	description={canManageTags
		? 'Choose a tag, or make a new one.'
		: 'Choose a tag. Ask someone who manages tags for a new one.'}
>
	<form id={formId} method="POST" {action} use:enhance={notify} class="flex flex-col gap-3">
		<Select
			name="tagId"
			aria-label="Tag to add"
			placeholder="Choose a tag…"
			bind:value={choice}
			{options}
		/>
		{#if choice === 'new'}
			<Input
				name="newTag"
				aria-label="New tag name"
				placeholder="New tag name"
				required
				maxlength={50}
			/>
		{/if}
	</form>
	{#snippet footer()}
		<Button type="button" variant="ghost" onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" variant="primary" form={formId} disabled={!choice}>Add</Button>
	{/snippet}
</Dialog>

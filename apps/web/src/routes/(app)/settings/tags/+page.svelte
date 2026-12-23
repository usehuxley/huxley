<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Badge, Button, Card, Field, Input, Select, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let canTags = $derived(data.user.grantedPermissions.includes('tag:manage'));
	type Tone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger' | 'info';

	const colors = ['neutral', 'accent', 'success', 'warning', 'danger', 'info'].map((c) => ({
		value: c,
		label: c[0].toUpperCase() + c.slice(1)
	}));

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update();
			if (result.type === 'success' || result.type === 'failure') {
				toast.push({
					title: String(result.data?.message ?? 'Done'),
					tone: result.type === 'success' ? 'success' : 'danger'
				});
			}
		};
	};
</script>

<PageTitle title="Tags · Settings" />

<div class="flex flex-col gap-6">
	<Card
		title="Tags"
		description="Labels you can put on organizations, and on workflows, forms, scripts, snippets and datasets."
	>
		{#if data.tags.length === 0}
			<p class="text-sm text-fg-muted">No tags yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border">
				{#each data.tags as tag (tag.id)}
					<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<p class="flex items-center gap-2 text-sm text-fg">
							<Badge tone={tag.color as Tone}>{tag.name}</Badge>
							<span class="text-fg-muted">{tag.usage} record{tag.usage === 1 ? '' : 's'}</span>
						</p>
						{#if canTags}
							<form method="POST" action="?/deleteTag" use:enhance={notify}>
								<input type="hidden" name="id" value={tag.id} />
								<Button type="submit" size="sm" aria-label="Delete tag {tag.name}">Delete</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		{#if canTags}
			<form
				method="POST"
				action="?/createTag"
				class="mt-6 flex flex-wrap items-end gap-2 border-t border-border pt-4"
				use:enhance={notify}
			>
				<Field label="Tag name" for="tagName">
					<Input id="tagName" name="name" required maxlength={50} />
				</Field>
				<Field label="Color" for="tagColor">
					<Select id="tagColor" name="color" value="neutral" options={colors} />
				</Field>
				<Button type="submit" variant="primary">Add Tag</Button>
			</form>
		{/if}
	</Card>
</div>

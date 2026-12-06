<!--
	Name and description for a library item, from the pencil by its name.
	They aren't versioned: saving posts to the page's `details` action at
	once. `extra` adds hidden fields that action needs (kept as they are).
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Dialog, Field, Input } from '@usehuxley/ui';
	import type { Snippet } from 'svelte';

	let {
		open = $bindable(false),
		name,
		description,
		action = '?/details',
		extra
	}: {
		open?: boolean;
		name: string;
		description: string | null | undefined;
		action?: string;
		extra?: Snippet;
	} = $props();
</script>

<Dialog
	bind:open
	title="Name and description"
	description="These change at once, not with the next version."
>
	<form
		method="POST"
		{action}
		id="rename-form"
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				await update({ reset: false });
				if (result.type === 'success') open = false;
			}}
	>
		{@render extra?.()}
		<Field label="Name" for="rename-name">
			<Input id="rename-name" name="name" required maxlength={200} value={name} />
		</Field>
		<Field label="Description" for="rename-description" hint="Shown under About.">
			<textarea
				id="rename-description"
				name="description"
				rows="3"
				maxlength="2000"
				class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg focus:border-accent focus:outline-none"
				>{description ?? ''}</textarea
			>
		</Field>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (open = false)}>Cancel</Button>
		<Button type="submit" form="rename-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

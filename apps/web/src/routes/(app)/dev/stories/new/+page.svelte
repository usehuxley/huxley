<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { Button, Card } from '@usehuxley/ui';
	import StoryFields from '#lib/dev/StoryFields.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<PageTitle title="New Story · Development" />

<div class="mx-auto flex max-w-3xl flex-col gap-5">
	<h1 class="text-2xl font-semibold text-fg">New Story</h1>
	{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	<Card>
		<form method="POST" use:enhance class="flex flex-col gap-5">
			<StoryFields refs={data.refs} orgId={data.orgId} errors={form?.errors} />
			<div class="flex justify-end gap-2">
				<Button href="/dev/stories">Cancel</Button>
				<Button type="submit" variant="primary">Create Story</Button>
			</div>
		</form>
	</Card>
</div>

<script lang="ts">
	import { enhance } from '$app/forms';
	import { ArticleBody, Badge, Button, Card, EmptyState, Field, Input } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head><title>Policies</title></svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-4">
	<h1 class="text-2xl font-semibold text-fg">Policies</h1>
	{#if data.policies.length === 0}
		<EmptyState title="Nothing to read" description="Policies you're asked to read show here." />
	{/if}
	{#each data.policies as p (p.attestationId)}
		<Card title={p.title} description="Version {p.version}">
			{#snippet actions()}
				{#if p.attestedAt}<Badge tone="success">
						Read {new Date(p.attestedAt).toLocaleDateString()}
					</Badge>{/if}
			{/snippet}
			<details open={!p.attestedAt}>
				<summary class="cursor-pointer text-sm text-fg-muted">Read the policy</summary>
				<div class="mt-2"><ArticleBody html={p.html} label={p.title} /></div>
			</details>
			{#if !p.attestedAt}
				<form method="POST" class="mt-3 flex flex-wrap items-end gap-2" use:enhance>
					<input type="hidden" name="attestationId" value={p.attestationId} />
					<Field label="Your full name" for="name-{p.attestationId}">
						<Input
							id="name-{p.attestationId}"
							name="name"
							required
							maxlength={200}
							autocomplete="name"
						/>
					</Field>
					<Button type="submit" variant="primary">I've Read It</Button>
				</form>
			{/if}
			{#if form?.read === p.attestationId && form.message}
				<p class="mt-2 text-sm text-fg" role="status">{form.message}</p>
			{/if}
		</Card>
	{/each}
</div>

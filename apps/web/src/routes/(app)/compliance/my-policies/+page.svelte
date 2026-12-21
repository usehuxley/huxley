<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { ArticleBody, Badge, Button, Card, EmptyState, Field, Input } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<PageTitle title="Policies to Read" />

<div class="flex flex-col gap-5">
	<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Policies to Read</h1>
	{#if data.policies.length === 0}
		<EmptyState title="Nothing to read" description="Policies you're asked to read show here." />
	{/if}
	{#each data.policies as p (p.attestationId)}
		<Card title={p.title} description="{p.orgName} · version {p.version}">
			{#snippet actions()}
				{#if p.attestedAt}<Badge tone="success">
						Read {new Date(p.attestedAt).toLocaleDateString()}
					</Badge>{/if}
			{/snippet}
			<details open={!p.attestedAt}>
				<summary class="cursor-pointer text-sm text-fg-muted">The policy</summary>
				<div class="mt-2"><ArticleBody html={p.html} label={p.title} /></div>
			</details>
			{#if !p.attestedAt}
				<form
					method="POST"
					action="?/attest"
					class="mt-3 flex flex-wrap items-end gap-2"
					use:enhance={toasted()}
				>
					<input type="hidden" name="attestationId" value={p.attestationId} />
					<Field label="Your full name" for="name-{p.attestationId}">
						<Input
							id="name-{p.attestationId}"
							name="name"
							required
							maxlength={200}
							value={data.name}
						/>
					</Field>
					<Button type="submit" variant="primary">I've Read It</Button>
				</form>
			{/if}
		</Card>
	{/each}
</div>

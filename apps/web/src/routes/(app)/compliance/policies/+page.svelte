<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let adding = $state(false);
	let template = $state('');
	let title = $state('');
	$effect(() => {
		const t = data.templates.find((x) => x.key === template);
		if (t) title = t.title;
	});
	const STATUS: Record<string, string> = {
		draft: 'Draft',
		published: 'Published',
		retired: 'Retired'
	};
</script>

<svelte:head>
	<title>Policies · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Policies</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Each organization's policies: versioned, approved, published, and read by the people they
				apply to.
			</p>
		</div>
		{#if data.canAssess}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> Start a policy
				</Button>
			</div>
		{/if}
	</div>

	<form method="GET" class="flex items-center gap-2">
		<label for="org" class="sr-only">Organization</label>
		<Select
			id="org"
			name="org"
			value={data.orgId}
			options={[{ value: '', label: 'Every organization' }, ...data.orgs]}
		/>
		<Button type="submit">Show</Button>
	</form>

	{#if data.policies.length === 0}
		<EmptyState
			title="No policies yet"
			description="Start one from a template, such as acceptable use or backup."
		/>
	{:else}
		<Card>
			<ul class="divide-y divide-border" aria-label="Policies">
				{#each data.policies as p (p.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/compliance/policies/[id]', { id: p.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{p.title}
							</a>
							<p class="text-xs text-fg-subtle">
								{p.orgName}{#if p.publishedVersion}
									· version {p.publishedVersion}{/if}{#if p.attestationsRequested}
									· read by {p.attestationsDone} of {p.attestationsRequested}{/if}
							</p>
						</div>
						{#if p.reviewDue}<Badge tone="warning">Review due</Badge>{/if}
						{#if p.latestStatus !== 'published' && p.status === 'published'}<Badge tone="info">
								Revision drafted
							</Badge>{/if}
						<Badge tone={p.status === 'published' ? 'success' : 'neutral'}>
							{STATUS[p.status]}
						</Badge>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

<Dialog bind:open={adding} title="Start a policy">
	<form id="policy-form" method="POST" action="?/create" class="grid gap-3" use:enhance={toasted()}>
		<Field label="For" for="pol-org">
			<Select id="pol-org" name="orgId" options={data.orgs} />
		</Field>
		<Field label="Start from" for="pol-template">
			<Select
				id="pol-template"
				name="template"
				bind:value={template}
				options={[
					{ value: '', label: 'A blank page' },
					...data.templates.map((t) => ({ value: t.key, label: t.title }))
				]}
			/>
		</Field>
		<Field label="Title" for="pol-title">
			<Input id="pol-title" name="title" required maxlength={200} bind:value={title} />
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="policy-form" variant="primary">Start it</Button>
	{/snippet}
</Dialog>

<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import { Workflow } from '@lucide/svelte';
	import FolderBrowser from '#lib/folders/FolderBrowser.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let canWrite = $derived(data.user.grantedPermissions.includes('workflow:write'));
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));

	// Search and status cover every folder.
	let query = $state('');
	let status = $state('');
	let searching = $derived(query.trim() !== '' || status !== '');
	type Summary = (typeof data.workflows)[number];
	function matches(w: Summary) {
		const q = query.trim().toLowerCase();
		if (q && !w.name.toLowerCase().includes(q) && !w.key.includes(q)) return false;
		if (status === 'published' && !(w.status === 'active' && w.currentVersion)) return false;
		if (status === 'draft' && !(w.status === 'active' && !w.currentVersion)) return false;
		if (status === 'archived' && w.status !== 'archived') return false;
		return true;
	}
</script>

<svelte:head>
	<title>Workflows · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header>
		<h1 class="text-2xl font-semibold text-fg">Workflows</h1>
		<p class="mt-1 text-sm text-fg-muted">
			Automations that run on a schedule, from a webhook, or when someone starts them.
			<a href={resolve('/(app)/runs')} class="text-accent hover:underline">All runs</a>
		</p>
	</header>

	<FolderBrowser
		plural="workflows"
		items={data.workflows}
		folders={data.folders}
		tagging={data.tagging}
		canManageTags={data.user.grantedPermissions.includes('tag:manage')}
		orgs={data.orgs}
		{canWrite}
		{matches}
		{searching}
		emptyDescription="Create one below to automate a task."
	>
		{#snippet toolbar()}
			<div class="w-64">
				<Field label="Search workflows" for="wf-search">
					<Input id="wf-search" type="search" bind:value={query} placeholder="Name or key" />
				</Field>
			</div>
			<div class="w-44">
				<Field label="Status" for="wf-status">
					<Select
						id="wf-status"
						bind:value={status}
						options={[
							{ value: '', label: 'Any' },
							{ value: 'published', label: 'Published' },
							{ value: 'draft', label: 'Draft only' },
							{ value: 'archived', label: 'Archived' }
						]}
					/>
				</Field>
			</div>
		{/snippet}
		{#snippet row(workflow: Summary, path: string | undefined)}
			<div class="min-w-0">
				<a
					href={resolve('/(app)/workflows/[id]', { id: workflow.id })}
					class="text-sm font-medium text-fg hover:underline"
				>
					{workflow.name}
				</a>
				<p class="mt-0.5 font-mono text-xs text-fg-muted">
					{workflow.key} · {orgName.get(workflow.orgId) ?? 'Unknown organization'}{#if path}
						· {path}{/if}
				</p>
			</div>
			<div class="flex items-center gap-2">
				{#if workflow.status === 'archived'}
					<Badge tone="neutral">Archived</Badge>
				{:else if workflow.currentVersion}
					<Badge tone="success">Version {workflow.currentVersion}</Badge>
				{:else}
					<Badge tone="warning">Draft</Badge>
				{/if}
			</div>
		{/snippet}
		{#snippet emptyIcon()}<Workflow size={20} />{/snippet}
	</FolderBrowser>

	{#if canWrite}
		<Card title="New workflow" description="Starts as a draft with one step to show the shape.">
			<form method="POST" action="?/create" class="flex flex-wrap items-end gap-3" use:enhance>
				<Field label="Name" for="name">
					<Input id="name" name="name" required maxlength={200} />
				</Field>
				<Field label="Key" for="key" hint="Optional; made from the name">
					<Input id="key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
				</Field>
				<Field label="Organization" for="orgId">
					<Select id="orgId" name="orgId" options={orgOptions} bind:value={orgId} />
				</Field>
				<Button type="submit">Create</Button>
			</form>
			{#if form && 'message' in form && form.message}<p
					class="mt-3 text-sm text-danger"
					role="alert"
				>
					{form.message}
				</p>{/if}
			<p class="mt-3 text-sm text-fg-muted">
				Or <a href={resolve('/(app)/workflows/templates')} class="text-accent hover:underline">
					start from a template
				</a>.
			</p>
		</Card>
	{/if}
</div>

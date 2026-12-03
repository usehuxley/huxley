<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import { ClipboardList } from '@lucide/svelte';
	import FolderBrowser from '#lib/folders/FolderBrowser.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let granted = $derived(data.user.grantedPermissions);
	let canManage = $derived(granted.includes('form:manage'));
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
	type FormRow = (typeof data.forms)[number];
</script>

<svelte:head>
	<title>Forms · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header>
		<h1 class="text-2xl font-semibold text-fg">Forms</h1>
		<p class="mt-1 text-sm text-fg-muted">Fill one in to start the workflows that listen for it.</p>
	</header>
	<FolderBrowser
		plural="forms"
		items={data.forms}
		folders={data.folders}
		tagging={data.tagging}
		canManageTags={data.user.grantedPermissions.includes('tag:manage')}
		orgs={data.orgs}
		canWrite={canManage}
		emptyDescription="Forms you can fill in show up here."
	>
		{#snippet row(f: FormRow, path: string | undefined)}
			<div class="min-w-0">
				<a
					href={resolve('/(app)/forms/[id]', { id: f.id })}
					class="text-sm font-medium text-fg hover:underline"
				>
					{f.name}
				</a>
				{#if f.description || path}<p class="text-xs text-fg-muted">
						{f.description ?? ''}{#if f.description && path}
							·
						{/if}{path ?? ''}
					</p>{/if}
			</div>
			<div class="flex items-center gap-2">
				{#if f.archived}<Badge tone="neutral">Archived</Badge>{/if}
				{#if canManage}
					<a
						href={resolve('/(app)/forms/[id]/edit', { id: f.id })}
						class="text-sm text-accent hover:underline"
					>
						Edit
					</a>
				{/if}
			</div>
		{/snippet}
		{#snippet emptyIcon()}<ClipboardList size={20} />{/snippet}
	</FolderBrowser>
	{#if canManage}
		<Card title="New form">
			<form method="POST" action="?/create" use:enhance class="flex flex-wrap items-end gap-3">
				<Field label="Name" for="name">
					<Input id="name" name="name" required maxlength={200} />
				</Field>
				<Field label="Organization" for="orgId">
					<Select id="orgId" name="orgId" options={orgOptions} bind:value={orgId} />
				</Field>
				<Button type="submit">Create</Button>
			</form>
			{#if form?.message}<p class="mt-3 text-sm text-danger" role="alert">{form.message}</p>{/if}
		</Card>
	{/if}
</div>

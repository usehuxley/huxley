<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import { TextQuote } from '@lucide/svelte';
	import FolderBrowser from '#lib/folders/FolderBrowser.svelte';
	import { FORMATS, FORMAT_OPTIONS } from '#lib/snippets/formats.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let canManage = $derived(data.user.grantedPermissions.includes('snippet:manage'));
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
	type SnippetRow = (typeof data.snippets)[number];

	let query = $state('');
	let needle = $derived(query.trim().toLowerCase());
	const matches = (s: SnippetRow) =>
		[s.name, s.key, s.description ?? ''].some((t) => t.toLowerCase().includes(needle));
</script>

<svelte:head>
	<title>Snippets · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header>
		<h1 class="text-2xl font-semibold text-fg">Snippets</h1>
		<p class="mt-1 text-sm text-fg-muted">
			Reusable text for workflows (JSON, HTML, Markdown, AI prompts) read with
			<code class="font-mono text-xs">{"{{ snippet('key') }}"}</code>. Every change is kept as a
			version; organizations below share this library.
		</p>
	</header>
	<FolderBrowser
		plural="snippets"
		items={data.snippets}
		folders={data.folders}
		tagging={data.tagging}
		canManageTags={data.user.grantedPermissions.includes('tag:manage')}
		orgs={data.orgs}
		canWrite={canManage}
		searching={needle !== ''}
		{matches}
		emptyDescription={canManage ? 'Add one below.' : 'None have been added yet.'}
	>
		{#snippet toolbar()}
			<div class="w-64">
				<Field label="Search snippets" for="snippet-search">
					<Input id="snippet-search" type="search" bind:value={query} />
				</Field>
			</div>
		{/snippet}
		{#snippet row(snippet: SnippetRow, path: string | undefined)}
			<div class="min-w-0">
				<a
					href={resolve('/(app)/snippets/[id]', { id: snippet.id })}
					class="text-sm font-medium text-fg hover:underline"
				>
					{snippet.name}
				</a>
				<p class="truncate font-mono text-xs text-fg-muted">
					{snippet.key}{#if path}
						· {path}{/if}
				</p>
			</div>
			<div class="flex items-center gap-2">
				<Badge tone="neutral">{FORMATS[snippet.format].label}</Badge>
				<Badge tone="info">v{snippet.currentVersion}</Badge>
				{#if snippet.archived}<Badge tone="neutral">Archived</Badge>{/if}
			</div>
		{/snippet}
		{#snippet emptyIcon()}<TextQuote size={20} />{/snippet}
	</FolderBrowser>
	{#if canManage}
		<Card title="New snippet">
			<form method="POST" action="?/create" use:enhance class="flex flex-wrap items-end gap-3">
				<Field label="Name" for="name">
					<Input id="name" name="name" required maxlength={200} />
				</Field>
				<Field label="Key" for="key" hint="Optional: made from the name">
					<Input id="key" name="key" maxlength={64} pattern="[a-z][a-z0-9\-]*" />
				</Field>
				<Field label="Format" for="format">
					<Select id="format" name="format" options={FORMAT_OPTIONS} value="text" />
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

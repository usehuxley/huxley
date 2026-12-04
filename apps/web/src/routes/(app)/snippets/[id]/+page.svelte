<script lang="ts">
	import DraftBar from '#lib/library/DraftBar.svelte';
	import ItemTags from '#lib/tags/ItemTags.svelte';
	import { fromPack } from '#lib/packs/origin.ts';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArrowLeft } from '@lucide/svelte';
	import { Badge, Button, Card, CodeEditor, Field, Input, Select } from '@usehuxley/ui';
	import { FORMATS, FORMAT_OPTIONS } from '#lib/snippets/formats.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let snippet = $derived(data.snippet);
	let canManage = $derived(
		data.user.grantedPermissions.includes('snippet:manage') && !snippet.archived
	);
	// What's being edited: the draft (again after a save; kept if a save fails).
	let content = $derived(
		form && 'content' in form && typeof form.content === 'string' ? form.content : snippet.draft
	);
	let unsaved = $derived(content !== snippet.draft);
	let format = $derived(FORMATS[snippet.format]);
	let usage = $derived(`{{ snippet('${snippet.key}') }}`);
	let rendered = $derived(`{{ snippet('${snippet.key}', render=true) }}`);
	const when = (v: string) => new Date(v).toLocaleString();
</script>

<svelte:head>
	<title>{snippet.name} · Snippets · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header>
		<a
			href={resolve('/(app)/snippets')}
			class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
		>
			<ArrowLeft size={14} /> Snippets
		</a>
		<h1 class="mt-2 flex flex-wrap items-center gap-2 text-2xl font-semibold text-fg">
			{snippet.name}
			{#if snippet.archived}<Badge tone="neutral">Archived</Badge>{/if}
			{#if snippet.system}<Badge tone="neutral">Built in</Badge>{/if}
		</h1>
		<p class="mt-1 text-sm text-fg-muted">
			<span class="font-mono">{snippet.key}</span> · {format.label}
		</p>
		{#if snippet.description}<p class="mt-1 text-sm text-fg-muted">{snippet.description}</p>{/if}
		<ItemTags
			tags={data.tagging.tags}
			allTags={data.tagging.allTags}
			canEdit={data.user.grantedPermissions.includes('snippet:manage')}
			canManageTags={data.user.grantedPermissions.includes('tag:manage')}
		/>
		<div class="mt-3">
			<DraftBar
				currentVersion={snippet.currentVersion}
				draftChanged={snippet.draftChanged}
				{unsaved}
				canEdit={canManage}
				draftForm="draft-form"
				what="Workflows read version {(snippet.currentVersion ?? 0) +
					1} from then on; a run keeps the version it first read."
			/>
		</div>
	</header>
	{#if form?.message}<p class="text-sm text-fg" role="status">{form.message}</p>{/if}

	{#if data.old}
		<Card title="Version {data.old.version} (read-only)">
			<CodeEditor
				label="Version {data.old.version} content"
				language={format.editor}
				value={data.old.content}
				readonly
			/>
			<a
				href={resolve('/(app)/snippets/[id]', { id: snippet.id })}
				class="mt-2 inline-block text-sm text-accent hover:underline"
			>
				Back to the draft
			</a>
		</Card>
	{/if}

	<div class="grid gap-6 lg:grid-cols-3">
		<div class="lg:col-span-2">
			<Card
				title="Draft"
				description="Saving keeps it as a draft; publishing makes it the version workflows read."
			>
				<form
					method="POST"
					action="?/save"
					id="draft-form"
					use:enhance={() =>
						({ update }) =>
							update({ reset: false })}
					class="flex flex-col gap-3"
				>
					<input type="hidden" name="revision" value={snippet.revision} />
					<CodeEditor
						name="content"
						label="Snippet content"
						language={format.editor}
						lines={24}
						readonly={!canManage}
						bind:value={content}
					/>
				</form>
			</Card>
		</div>
		<div class="flex flex-col gap-6">
			<Card title="Use it" description="In any workflow expression:">
				<div class="flex flex-col gap-2 text-sm">
					<code class="rounded bg-surface-sunken px-2 py-1 font-mono text-xs break-all">
						{usage}
					</code>
					<p class="text-fg-muted">
						The text as it is{snippet.format === 'json' ? ' (parsed, as a value)' : ''}. To fill in
						its <code class="font-mono text-xs">{'{{ … }}'}</code> with the run's inputs, steps and variables:
					</p>
					<code class="rounded bg-surface-sunken px-2 py-1 font-mono text-xs break-all">
						{rendered}
					</code>
					<p class="text-fg-muted">
						Other keyword arguments render it too and become names in it, e.g.
						<code class="font-mono text-xs">snippet('{snippet.key}', name='Ada')</code>. A run keeps
						the version it first read.
					</p>
				</div>
			</Card>
			{#if data.user.grantedPermissions.includes('snippet:manage')}
				<Card title="Details">
					<form method="POST" action="?/details" use:enhance class="flex flex-col gap-3">
						<Field label="Name" for="snippet-name">
							<Input
								id="snippet-name"
								name="name"
								value={snippet.name}
								required
								maxlength={200}
								disabled={snippet.archived}
							/>
						</Field>
						<Field label="Description" for="snippet-description">
							<Input
								id="snippet-description"
								name="description"
								value={snippet.description ?? ''}
								maxlength={2000}
								disabled={snippet.archived}
							/>
						</Field>
						<Field label="Format" for="snippet-format">
							<Select
								id="snippet-format"
								name="format"
								options={FORMAT_OPTIONS}
								value={snippet.format}
								disabled={snippet.archived}
							/>
						</Field>
						{#if !snippet.archived}
							<div><Button type="submit" variant="secondary">Save details</Button></div>
						{/if}
					</form>
					<form
						method="POST"
						action={snippet.archived ? '?/restore' : '?/archive'}
						use:enhance
						class="mt-3"
					>
						<Button type="submit" variant="ghost">
							{snippet.archived ? 'Restore' : 'Archive'}
						</Button>
					</form>
				</Card>
			{/if}
			<Card title="Versions">
				{#if data.versions.length === 0}
					<p class="text-sm text-fg-muted">Not published yet.</p>
				{/if}
				<ul class="flex flex-col gap-2 text-sm" aria-label="Versions">
					{#each data.versions as v (v.version)}
						<li>
							<a
								href="{resolve('/(app)/snippets/[id]', { id: snippet.id })}?version={v.version}"
								class="font-medium text-accent hover:underline"
							>
								Version {v.version}
							</a>
							{#if v.version === snippet.currentVersion}<Badge tone="success">Live</Badge>{/if}
							<span class="text-fg-muted">· {when(v.createdAt)}</span>
							{#if v.pack}<p class="text-xs text-fg-muted">{fromPack(v.pack)}</p>{/if}
							{#if v.notes}<p class="text-fg-muted">{v.notes}</p>{/if}
						</li>
					{/each}
				</ul>
			</Card>
		</div>
	</div>
</div>

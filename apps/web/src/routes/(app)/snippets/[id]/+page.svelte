<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Archive, ArchiveRestore, History, Trash2 } from '@lucide/svelte';
	import DeleteItemDialog from '#lib/lists/DeleteItemDialog.svelte';
	import { Badge, Button, CodeEditor, Field, Select, tray } from '@usehuxley/ui';
	import DraftBar from '#lib/library/DraftBar.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import VersionsDrawer from '#lib/library/VersionsDrawer.svelte';
	import { crumbsOf, toastMessages } from '#lib/library/editor.svelte.ts';
	import { fromPack } from '#lib/packs/origin.ts';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import { FORMATS, FORMAT_OPTIONS } from '#lib/snippets/formats.ts';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let snippet = $derived(data.snippet);
	let canManage = $derived(data.user.grantedPermissions.includes('snippet:manage'));
	let canEdit = $derived(canManage && !snippet.archived);

	$effect(() => {
		tray.open({
			key: `snippet:${snippet.id}`,
			kind: 'other',
			href: `/snippets/${snippet.id}`,
			title: snippet.name,
			subtitle: 'Snippet'
		});
	});
	toastMessages(() => form);

	// What's being edited: the draft (again after a save; kept if a save fails).
	let content = $derived(
		form && 'content' in form && typeof form.content === 'string' ? form.content : snippet.draft
	);
	let unsaved = $derived(content !== snippet.draft);
	// Leaving the page keeps the edits; they're back when it opens again.
	const kept = keepUnsaved({
		key: () => `snippet:${snippet.id}`,
		revision: () => snippet.revision,
		unsaved: () => unsaved,
		value: () => content,
		restore: (v) => (content = v)
	});
	function discard() {
		content = snippet.draft;
		kept.discard();
	}
	let format = $derived(FORMATS[snippet.format]);
	let usage = $derived(`{{ snippet('${snippet.key}') }}`);
	let rendered = $derived(`{{ snippet('${snippet.key}', render=true) }}`);

	let versionsOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	let saveForm = $state<HTMLFormElement>();
	let draftHref = $derived(resolve('/(app)/snippets/[id]', { id: snippet.id }));

	function onkeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && canEdit) {
			e.preventDefault();
			if (unsaved) saveForm?.requestSubmit();
		}
	}
	const menuItem =
		'flex w-full items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] text-fg hover:bg-surface-sunken';
	const keep =
		() =>
		async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) =>
			update({ reset: false });
</script>

<svelte:head>
	<title>{snippet.name} · Snippets · Huxley</title>
</svelte:head>

<svelte:window {onkeydown} />

<!-- What Save draft submits. -->
<form
	bind:this={saveForm}
	method="POST"
	action="?/save"
	id="draft-form"
	class="hidden"
	use:enhance={keep}
>
	<input type="hidden" name="revision" value={snippet.revision} />
	<input type="hidden" name="content" value={content} />
</form>

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<EditorHeader
		section="Snippets"
		sectionHref={resolve('/(app)/snippets')}
		crumbs={crumbsOf(data.folders, snippet.folderId)}
		name={snippet.name}
		itemKey={snippet.key}
		renameLabel="Rename or describe the snippet"
		onrename={canEdit ? () => (renameOpen = true) : undefined}
	>
		{#snippet badges()}
			<Badge tone="neutral">{format.label}</Badge>
			{#if snippet.system}<Badge tone="neutral">Built in</Badge>{/if}
			{#if snippet.archived}
				<Badge tone="neutral">Archived</Badge>
			{:else if snippet.currentVersion}
				<Badge tone="success">Version {snippet.currentVersion} published</Badge>
			{:else}
				<Badge tone="warning">Not published</Badge>
			{/if}
			{#if snippet.currentVersion && snippet.draftChanged && !unsaved}
				<Badge tone="warning">Draft not published</Badge>
			{/if}
		{/snippet}
		{#snippet actions()}
			<TagsButton
				tags={data.tagging.tags}
				allTags={data.tagging.allTags}
				canEdit={canManage}
				canManageTags={data.user.grantedPermissions.includes('tag:manage')}
				noun="snippet"
			/>
			<Button variant="secondary" size="sm" onclick={() => (versionsOpen = true)}>
				<History size={15} /> Versions
			</Button>
			<DraftBar
				currentVersion={snippet.currentVersion}
				draftChanged={snippet.draftChanged}
				{unsaved}
				{canEdit}
				ondiscard={discard}
				draftForm="draft-form"
				what="Workflows read version {(snippet.currentVersion ?? 0) +
					1} from then on; a run keeps the version it first read."
				badges={false}
			/>
		{/snippet}
		{#snippet menu(close: () => void)}
			{#if canManage}
				<form
					method="POST"
					action={snippet.archived ? '?/restore' : '?/archive'}
					use:enhance={() => {
						close();
						return keep();
					}}
				>
					<button type="submit" class="{menuItem} {snippet.archived ? '' : 'text-danger'}">
						{#if snippet.archived}
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						{:else}
							<Archive size={15} /> Archive
						{/if}
					</button>
				</form>
				{#if !snippet.system}
					<button
						type="button"
						class="{menuItem} text-danger"
						onclick={() => {
							close();
							deleteOpen = true;
						}}
					>
						<Trash2 size={15} /> Delete…
					</button>
				{/if}
			{:else}
				<p class="px-2 py-1.5 text-[13px] text-fg-muted">Nothing more here.</p>
			{/if}
		{/snippet}
	</EditorHeader>

	<div
		class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
	>
		<div class="flex min-h-[28rem] min-w-0 flex-col bg-surface lg:min-h-0">
			{#if data.old}
				<div
					class="flex flex-wrap items-center gap-3 border-b border-warning/40 bg-warning/10 px-4 py-2 text-[13px] text-fg"
					role="status"
				>
					<span class="font-semibold">Version {data.old.version} (read-only)</span>
					<a href={draftHref} class="font-semibold text-accent hover:underline">
						Back to the Draft
					</a>
				</div>
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						label="Version {data.old.version} content"
						language={format.editor}
						value={data.old.content}
						lines={28}
						fill
						readonly
					/>
				</div>
			{:else}
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						id="content"
						label="Snippet content"
						language={format.editor}
						lines={28}
						fill
						readonly={!canEdit}
						bind:value={content}
					/>
				</div>
			{/if}
		</div>
		<aside
			class="flex min-h-0 flex-col overflow-y-auto border-t border-border bg-surface px-[18px] pt-4 pb-5 lg:border-t-0 lg:border-l"
			aria-label="Side panel"
		>
			<div class="flex flex-col gap-5">
				<div>
					<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Snippet</p>
					<h2 class="text-[17px] font-extrabold tracking-tight text-fg">Overview</h2>
					<p class="mt-0.5 text-[12.5px] text-fg-muted">
						The draft: saving keeps it as a draft; publishing makes it the version workflows read.
					</p>
				</div>

				<section class="flex flex-col gap-2">
					{@render sectionTitle('About')}
					{#if snippet.description}
						<p class="text-[13.5px] text-fg-muted">{snippet.description}</p>
					{:else if canEdit}
						<p class="text-[13.5px] text-fg-subtle">No description.</p>
					{/if}
					{#if canEdit}
						<div>
							<button
								type="button"
								class="text-[13px] font-semibold text-accent hover:underline"
								onclick={() => (renameOpen = true)}
							>
								Edit Name and Description
							</button>
						</div>
					{/if}
					{#if data.versions[0]?.pack}
						<p class="text-[13px] text-fg-muted">{fromPack(data.versions[0].pack)}</p>
					{/if}
				</section>

				<section class="flex flex-col gap-2 text-[13px]" aria-label="Use it">
					{@render sectionTitle('Use it')}
					<p class="text-fg-muted">In any workflow expression:</p>
					<code class="rounded bg-surface-sunken px-2 py-1 font-mono text-xs break-all text-fg">
						{usage}
					</code>
					<p class="text-fg-muted">
						The text as it is{snippet.format === 'json' ? ' (parsed, as a value)' : ''}. To fill in
						its <code class="font-mono text-xs">{'{{ … }}'}</code> with the run's inputs, steps and variables:
					</p>
					<code class="rounded bg-surface-sunken px-2 py-1 font-mono text-xs break-all text-fg">
						{rendered}
					</code>
					<p class="text-fg-muted">
						Other keyword arguments render it too and become names in it, e.g.
						<code class="font-mono text-xs">snippet('{snippet.key}', name='Ada')</code>. A run keeps
						the version it first read.
					</p>
				</section>

				{#if canManage}
					<section class="flex flex-col gap-3">
						{@render sectionTitle('Format')}
						<form method="POST" action="?/details" use:enhance={keep} class="flex flex-col gap-3">
							<!-- Saved with the details: the name and description stay. -->
							<input type="hidden" name="name" value={snippet.name} />
							<input type="hidden" name="description" value={snippet.description ?? ''} />
							<Field
								label="Format"
								for="snippet-format"
								hint="How the editor highlights it, and how snippet() returns it. Changes at once."
							>
								<Select
									id="snippet-format"
									name="format"
									options={FORMAT_OPTIONS}
									value={snippet.format}
									disabled={snippet.archived}
								/>
							</Field>
							{#if !snippet.archived}
								<div><Button type="submit" variant="secondary" size="sm">Save Format</Button></div>
							{/if}
						</form>
					</section>
				{/if}
			</div>
		</aside>
	</div>
</div>

{#snippet sectionTitle(text: string)}
	<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">{text}</h3>
{/snippet}

<VersionsDrawer
	bind:open={versionsOpen}
	name={snippet.name}
	versions={data.versions}
	currentVersion={snippet.currentVersion}
	hrefOf={(version) => `${draftHref}?version=${version}`}
/>

<RenameDialog bind:open={renameOpen} name={snippet.name} description={snippet.description}>
	{#snippet extra()}
		<input type="hidden" name="format" value={snippet.format} />
	{/snippet}
</RenameDialog>

<DeleteItemDialog bind:open={deleteOpen} noun="snippet" id={snippet.id} name={snippet.name} />

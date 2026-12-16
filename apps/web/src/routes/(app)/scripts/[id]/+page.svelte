<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Archive, ArchiveRestore, History, Trash2, TriangleAlert } from '@lucide/svelte';
	import DeleteItemDialog from '#lib/lists/DeleteItemDialog.svelte';
	import { Badge, Button, CodeEditor, FormRenderer, tray } from '@usehuxley/ui';
	import DraftBar from '#lib/library/DraftBar.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import VersionsDrawer from '#lib/library/VersionsDrawer.svelte';
	import { crumbsOf, toastMessages } from '#lib/library/editor.svelte.ts';
	import { fromPack } from '#lib/packs/origin.ts';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import ScriptApprovals from '#lib/agents/ScriptApprovals.svelte';
	import RunOnDevices from '#lib/agents/RunOnDevices.svelte';
	import { editorLanguage, lintParameters, scriptWords } from '#lib/scripts/editor.ts';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let script = $derived(data.script);
	let canManage = $derived(data.user.grantedPermissions.includes('script:manage'));
	let canEdit = $derived(canManage && !script.archived);

	$effect(() => {
		tray.open({
			key: `script:${script.id}`,
			kind: 'other',
			href: `/scripts/${script.id}`,
			title: script.name,
			subtitle: 'Script'
		});
	});
	toastMessages(() => form);

	// What's being edited: the draft (again after a save; kept if a save fails).
	let savedParameters = $derived(JSON.stringify(script.draft.parameters, null, 2));
	let source = $state('');
	let parametersText = $state('');
	$effect(() => {
		const failed = form && 'source' in form;
		source = failed && typeof form.source === 'string' ? form.source : script.draft.source;
		parametersText =
			failed && typeof form.parametersText === 'string' ? form.parametersText : savedParameters;
	});
	let unsaved = $derived(source !== script.draft.source || parametersText !== savedParameters);
	// Leaving the page keeps the edits; they're back when it opens again.
	const kept = keepUnsaved({
		key: () => `script:${script.id}`,
		revision: () => script.revision,
		unsaved: () => unsaved,
		value: () => ({ source, parametersText }),
		restore: (v) => {
			source = v.source;
			parametersText = v.parametersText;
		}
	});
	function discard() {
		source = script.draft.source;
		parametersText = savedParameters;
		kept.discard();
	}
	const tryParse = (text: string): unknown => {
		try {
			return JSON.parse(text);
		} catch {
			return undefined;
		}
	};
	let preview = $state<Record<string, unknown>>({});
	let previewSchema = $derived(tryParse(parametersText));
	let language = $derived(
		script.language === 'pwsh'
			? 'PowerShell 7'
			: script.language === 'javascript'
				? 'JavaScript (Node.js)'
				: 'Python 3'
	);

	// The source or the parameters, in the editor's place.
	let tab = $state<'source' | 'parameters'>('source');
	let versionsOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	let saveForm = $state<HTMLFormElement>();
	let draftHref = $derived(resolve('/(app)/scripts/[id]', { id: script.id }));

	function onkeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && canEdit) {
			e.preventDefault();
			if (unsaved && previewSchema !== undefined) saveForm?.requestSubmit();
		}
	}
	const menuItem =
		'flex w-full items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] text-fg hover:bg-surface-sunken';
</script>

<svelte:head>
	<title>{script.name} · Scripts · Huxley</title>
</svelte:head>

<svelte:window {onkeydown} />

<!-- What Save draft submits. -->
<form
	bind:this={saveForm}
	method="POST"
	action="?/save"
	id="draft-form"
	class="hidden"
	use:enhance={() =>
		({ update }) =>
			update({ reset: false })}
>
	<input type="hidden" name="revision" value={script.revision} />
	<input type="hidden" name="source" value={source} />
	<input type="hidden" name="parameters" value={parametersText} />
</form>

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<EditorHeader
		section="Scripts"
		sectionHref={resolve('/(app)/scripts')}
		crumbs={crumbsOf(data.folders, script.folderId)}
		name={script.name}
		itemKey={script.key}
		renameLabel="Rename or describe the script"
		onrename={canEdit ? () => (renameOpen = true) : undefined}
	>
		{#snippet badges()}
			<Badge tone="neutral">{language}</Badge>
			{#if script.archived}
				<Badge tone="neutral">Archived</Badge>
			{:else if script.currentVersion}
				<Badge tone="success">Version {script.currentVersion} published</Badge>
			{:else}
				<Badge tone="warning">Not published</Badge>
			{/if}
			{#if script.currentVersion && script.draftChanged && !unsaved}
				<Badge tone="warning">Draft not published</Badge>
			{/if}
		{/snippet}
		{#snippet actions()}
			<div
				class="flex overflow-hidden rounded-control border border-border-strong"
				role="tablist"
				aria-label="Editor"
			>
				{#each [{ value: 'source', label: 'Source' }, { value: 'parameters', label: 'Parameters' }] as const as option (option.value)}
					<button
						type="button"
						role="tab"
						aria-selected={tab === option.value}
						disabled={!!data.old}
						class="px-3 py-1.5 text-[12.5px] font-semibold disabled:opacity-45 {tab === option.value
							? 'bg-fg text-surface'
							: 'text-fg-muted hover:text-fg'}"
						onclick={() => (tab = option.value)}
					>
						{option.label}
					</button>
				{/each}
			</div>
			<TagsButton
				tags={data.tagging.tags}
				allTags={data.tagging.allTags}
				canEdit={canManage}
				canManageTags={data.user.grantedPermissions.includes('tag:manage')}
				noun="script"
			/>
			<Button variant="secondary" size="sm" onclick={() => (versionsOpen = true)}>
				<History size={15} /> Versions
			</Button>
			<DraftBar
				currentVersion={script.currentVersion}
				draftChanged={script.draftChanged}
				{unsaved}
				{canEdit}
				ondiscard={discard}
				draftForm="draft-form"
				what="Script steps run version {(script.currentVersion ?? 0) + 1} from then on."
				blocked={previewSchema === undefined ? 'Fix the parameters first' : undefined}
				badges={false}
			/>
		{/snippet}
		{#snippet menu(close: () => void)}
			{#if canManage}
				<form
					method="POST"
					action={script.archived ? '?/restore' : '?/archive'}
					use:enhance={() => {
						close();
						return ({ update }) => update({ reset: false });
					}}
				>
					<button type="submit" class="{menuItem} {script.archived ? '' : 'text-danger'}">
						{#if script.archived}
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						{:else}
							<Archive size={15} /> Archive
						{/if}
					</button>
				</form>
				{#if !script.system}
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
						label="Version {data.old.version} source"
						language={editorLanguage(script.language)}
						value={data.old.source}
						lines={28}
						fill
						readonly
					/>
				</div>
			{:else if tab === 'source'}
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						id="source"
						label="Script source"
						language={editorLanguage(script.language)}
						lines={28}
						fill
						readonly={!canEdit}
						words={scriptWords(script.language, previewSchema)}
						bind:value={source}
					/>
				</div>
			{:else}
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						id="parameters"
						label="Parameters (JSON Schema)"
						language="json"
						lines={28}
						fill
						readonly={!canEdit}
						lint={lintParameters}
						bind:value={parametersText}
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
					<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Script</p>
					<h2 class="text-[17px] font-extrabold tracking-tight text-fg">Overview</h2>
					<p class="mt-0.5 text-[12.5px] text-fg-muted">
						The draft: saving keeps it as a draft; publishing makes it the version script steps run.
					</p>
				</div>

				{#if previewSchema === undefined}
					<p
						class="flex items-start gap-2 rounded-card bg-warning/10 px-3 py-2.5 text-[13px] text-fg"
						role="status"
					>
						<TriangleAlert size={15} class="mt-0.5 shrink-0 text-warning" />
						<span>
							The parameters aren't valid JSON.
							<button
								type="button"
								class="font-semibold underline underline-offset-2"
								onclick={() => (tab = 'parameters')}
							>
								Fix Them
							</button>
						</span>
					</p>
				{/if}

				<section class="flex flex-col gap-2">
					{@render sectionTitle('About')}
					{#if script.description}
						<p class="text-[13.5px] text-fg-muted">{script.description}</p>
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
					<dl class="grid grid-cols-[6rem_minmax(0,1fr)] gap-y-1.5 text-[13.5px]">
						<dt class="text-fg-subtle">Language</dt>
						<dd class="text-fg">{language}</dd>
						{#if data.versions[0]?.pack}
							<dt class="text-fg-subtle">From</dt>
							<dd class="text-fg">{fromPack(data.versions[0].pack)}</dd>
						{/if}
					</dl>
				</section>

				<section class="flex flex-col gap-2" aria-label="Parameters">
					{@render sectionTitle('What a step asks for')}
					{#if previewSchema === undefined}
						<p class="text-sm text-fg-muted">Not valid JSON yet.</p>
					{:else}
						<FormRenderer schema={previewSchema} bind:values={preview} idPrefix="param" />
					{/if}
					{#if tab === 'source' && !data.old}
						<div>
							<button
								type="button"
								class="text-[13px] font-semibold text-accent hover:underline"
								onclick={() => (tab = 'parameters')}
							>
								Edit the Parameters
							</button>
						</div>
					{/if}
				</section>

				{#if data.agentApprovals}
					<ScriptApprovals
						state={data.agentApprovals}
						scriptId={script.id}
						userId={data.user.id}
						canApprove={data.user.grantedPermissions.includes('agent:approve')}
					/>
				{/if}
				{#if data.agentRun && data.agentApprovals}
					<RunOnDevices
						version={data.agentRun.version}
						parameters={data.agentRun.parameters}
						devices={data.agentRun.devices}
						runs={data.agentRun.runs}
						approved={data.agentApprovals.approvals.filter((a) => !a.revoked).length >=
							data.agentApprovals.required}
					/>
				{/if}

				<section class="flex flex-col gap-1.5 text-[13px]">
					{@render sectionTitle('In workflows')}
					<p class="text-fg-muted">A Run script step runs the published version:</p>
					<code class="rounded bg-surface-sunken px-2 py-1 font-mono text-xs break-all text-fg">
						{`{ type: script, script: ${script.key}, with: { … } }`}
					</code>
				</section>
			</div>
		</aside>
	</div>
</div>

{#snippet sectionTitle(text: string)}
	<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">{text}</h3>
{/snippet}

<VersionsDrawer
	bind:open={versionsOpen}
	name={script.name}
	versions={data.versions}
	currentVersion={script.currentVersion}
	hrefOf={(version) => `${draftHref}?version=${version}`}
/>

<RenameDialog bind:open={renameOpen} name={script.name} description={script.description} />

<DeleteItemDialog bind:open={deleteOpen} noun="script" id={script.id} name={script.name} />

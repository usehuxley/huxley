<script lang="ts">
	import DraftBar from '#lib/library/DraftBar.svelte';
	import ItemTags from '#lib/tags/ItemTags.svelte';
	import { fromPack } from '#lib/packs/origin.ts';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArrowLeft } from '@lucide/svelte';
	import { Badge, Button, Card, CodeEditor, FormRenderer } from '@usehuxley/ui';
	import { editorLanguage, lintParameters, scriptWords } from '#lib/scripts/editor.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let script = $derived(data.script);
	let canManage = $derived(data.user.grantedPermissions.includes('script:manage'));
	let canEdit = $derived(canManage && !script.archived);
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
	const tryParse = (text: string): unknown => {
		try {
			return JSON.parse(text);
		} catch {
			return undefined;
		}
	};
	let preview = $state<Record<string, unknown>>({});
	let previewSchema = $derived(tryParse(parametersText));
	const when = (v: string) => new Date(v).toLocaleString();
</script>

<svelte:head>
	<title>{script.name} · Scripts · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header>
		<a
			href={resolve('/(app)/scripts')}
			class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
		>
			<ArrowLeft size={14} /> Scripts
		</a>
		<h1 class="mt-2 text-2xl font-semibold text-fg">{script.name}</h1>
		<p class="mt-1 text-sm text-fg-muted">
			<span class="font-mono">{script.key}</span> · {script.language === 'pwsh'
				? 'PowerShell 7'
				: script.language === 'javascript'
					? 'JavaScript (Node.js)'
					: 'Python 3'}
		</p>
		<ItemTags
			tags={data.tagging.tags}
			allTags={data.tagging.allTags}
			canEdit={data.user.grantedPermissions.includes('script:manage')}
			canManageTags={data.user.grantedPermissions.includes('tag:manage')}
		/>
		<div class="mt-3">
			<DraftBar
				currentVersion={script.currentVersion}
				draftChanged={script.draftChanged}
				{unsaved}
				{canEdit}
				draftForm="draft-form"
				what="Script steps run version {(script.currentVersion ?? 0) + 1} from then on."
			/>
		</div>
	</header>
	{#if form?.message}<p class="text-sm text-fg" role="status">{form.message}</p>{/if}

	{#if data.old}
		<Card title="Version {data.old.version} (read-only)">
			<CodeEditor
				label="Version {data.old.version} source"
				language={editorLanguage(script.language)}
				value={data.old.source}
				readonly
			/>
			<a
				href={resolve('/(app)/scripts/[id]', { id: script.id })}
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
				description="Saving keeps it as a draft; publishing makes it the version script steps run."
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
					<input type="hidden" name="revision" value={script.revision} />
					<CodeEditor
						name="source"
						label="Script source"
						language={editorLanguage(script.language)}
						lines={24}
						readonly={!canEdit}
						words={scriptWords(script.language, previewSchema)}
						bind:value={source}
					/>
					<p class="text-sm font-medium text-fg">Parameters (JSON Schema)</p>
					<CodeEditor
						id="parameters"
						name="parameters"
						label="Parameters (JSON Schema)"
						language="json"
						lines={10}
						readonly={!canEdit}
						lint={lintParameters}
						bind:value={parametersText}
					/>
				</form>
				{#if canManage}
					<form
						method="POST"
						action={script.archived ? '?/restore' : '?/archive'}
						use:enhance
						class="mt-3"
					>
						<Button type="submit" variant="ghost">{script.archived ? 'Restore' : 'Archive'}</Button>
					</form>
				{/if}
			</Card>
		</div>
		<div class="flex flex-col gap-6">
			<Card title="Parameters" description="What a step running it asks for.">
				{#if previewSchema === undefined}
					<p class="text-sm text-fg-muted">Not valid JSON yet.</p>
				{:else}
					<FormRenderer schema={previewSchema} bind:values={preview} idPrefix="param" />
				{/if}
			</Card>
			<Card title="Versions">
				{#if data.versions.length === 0}
					<p class="text-sm text-fg-muted">Not published yet.</p>
				{/if}
				<ul class="flex flex-col gap-2 text-sm" aria-label="Versions">
					{#each data.versions as v (v.version)}
						<li>
							<a
								href="{resolve('/(app)/scripts/[id]', { id: script.id })}?version={v.version}"
								class="font-medium text-accent hover:underline"
							>
								Version {v.version}
							</a>
							{#if v.version === script.currentVersion}<Badge tone="success">Live</Badge>{/if}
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

<!--
	The widget designer (ADR-134): a live preview of the widget at its size,
	over a range and organization you pick, beside its Data and Visual
	panels; or its YAML (Code). Save Draft and Publish like the other
	library items, with versions and tags.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { untrack } from 'svelte';
	import {
		Archive,
		ArchiveRestore,
		Code,
		History,
		PencilRuler,
		RefreshCw,
		RotateCcw,
		Trash2
	} from '@lucide/svelte';
	import { Badge, Button, CodeEditor, Select, tray } from '@usehuxley/ui';
	import { Widget } from '@usehuxley/widgets';
	import type { components } from '@usehuxley/api-client';
	import { RANGES } from '#lib/dashboards/spec.ts';
	import DeleteItemDialog from '#lib/lists/DeleteItemDialog.svelte';
	import DraftBar from '#lib/library/DraftBar.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import VersionsDrawer from '#lib/library/VersionsDrawer.svelte';
	import { crumbsOf, toastMessages } from '#lib/library/editor.svelte.ts';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import { fromPack } from '#lib/packs/origin.ts';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import { fromYaml } from '#lib/workflows/yaml.ts';
	import DataPanel from './DataPanel.svelte';
	import VisualPanel from './VisualPanel.svelte';
	import {
		cleanSpec,
		defaultSize,
		specFromDocument,
		widgetYaml,
		type Source,
		type WidgetResult,
		type WidgetSpec
	} from './spec.ts';

	type Item = components['schemas']['Item'];
	type Version = components['schemas']['ItemVersion'];

	let {
		item,
		versions,
		old,
		folders,
		tagging,
		sources,
		portalSources,
		orgs,
		permissions,
		form,
		sectionHref,
		selfHref
	}: {
		item: Item;
		versions: Version[];
		old: { version: number; spec: unknown } | null;
		folders: { id: string; name: string; parentId: string | null }[];
		tagging: { tags: components['schemas']['Tag'][]; allTags: components['schemas']['Tag'][] };
		sources: Source[];
		portalSources: string[];
		orgs: { value: string; label: string }[];
		permissions: string[];
		form: { message?: string; spec?: string } | null | undefined;
		sectionHref: string;
		selfHref: string;
	} = $props();

	let canManage = $derived(permissions.includes('dashboard:manage'));
	let canEdit = $derived(canManage && !item.archived && !old);

	$effect(() => {
		tray.open({
			key: `widget:${item.id}`,
			kind: 'other',
			href: selfHref,
			title: item.name,
			subtitle: 'Widget'
		});
	});
	toastMessages(() => form);

	const fromDraft = (): WidgetSpec =>
		JSON.parse(
			form && typeof form.spec === 'string'
				? form.spec
				: JSON.stringify(old ? old.spec : item.draft)
		) as WidgetSpec;
	let spec = $state<WidgetSpec>(fromDraft());
	let savedAt = $state(untrack(() => item.revision));
	$effect(() => {
		if (item.revision !== savedAt) {
			savedAt = item.revision;
			spec = fromDraft();
		}
	});
	let specJson = $derived(JSON.stringify(cleanSpec(spec)));
	let unsaved = $derived(
		!old && specJson !== JSON.stringify(cleanSpec(item.draft as unknown as WidgetSpec))
	);
	const kept = keepUnsaved({
		key: () => `widget:${item.id}`,
		revision: () => item.revision,
		unsaved: () => unsaved,
		value: () => specJson,
		restore: (v) => (spec = JSON.parse(v) as WidgetSpec)
	});
	function discard() {
		spec = JSON.parse(JSON.stringify(item.draft)) as WidgetSpec;
		kept.discard();
	}

	// The preview: run as you change it.
	let range = $state('last_30_days');
	let orgId = $state('');
	let result = $state<WidgetResult | null>(null);
	let problem = $state('');
	let loading = $state(false);
	let asked = 0;
	async function refresh() {
		const n = ++asked;
		loading = true;
		try {
			const res = await fetch('/widgets/run', {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					spec: cleanSpec(spec),
					title: item.name,
					range,
					orgId: orgId || null
				})
			});
			const body = (await res.json()) as WidgetResult & {
				detail?: string;
				title?: string;
				errors?: { pointer: string; message: string }[];
			};
			if (n !== asked) return;
			if (res.ok) {
				result = body;
				problem = '';
			} else {
				result = null;
				const field = body.errors?.[0];
				problem = field
					? `${field.pointer.replace(/^\/spec\//, '')}: ${field.message}`
					: (body.detail ?? body.title ?? 'Could not run it.');
			}
		} catch {
			if (n === asked) problem = 'Could not run it.';
		} finally {
			if (n === asked) loading = false;
		}
	}
	let timer: ReturnType<typeof setTimeout> | undefined;
	$effect(() => {
		// Rerun a moment after the spec, range or organization changes.
		void specJson;
		void range;
		void orgId;
		clearTimeout(timer);
		timer = setTimeout(() => void refresh(), 400);
		return () => clearTimeout(timer);
	});

	let size = $derived(spec.size ?? defaultSize(spec.visual.type));

	// Code: the widget's YAML document.
	let mode = $state<'design' | 'code'>('design');
	let yaml = $state('');
	let yamlProblem = $state('');
	$effect(() => {
		if (mode === 'code') {
			yaml = untrack(() => widgetYaml(item, spec));
			yamlProblem = '';
		}
	});
	function fromCode(text: string) {
		yaml = text;
		const parsed = fromYaml(text);
		if ('error' in parsed) {
			yamlProblem = parsed.error;
			return;
		}
		const found = specFromDocument(parsed.document);
		if ('error' in found) {
			yamlProblem = found.error;
			return;
		}
		yamlProblem = '';
		spec = found.spec;
	}

	let panel = $state<'data' | 'visual'>('data');
	let versionsOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	let saveForm = $state<HTMLFormElement>();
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
	const MODES = [
		{ value: 'design', label: 'Design', Icon: PencilRuler },
		{ value: 'code', label: 'Code', Icon: Code }
	] as const;
</script>

<svelte:window {onkeydown} />

<form
	bind:this={saveForm}
	method="POST"
	action="?/save"
	id="draft-form"
	class="hidden"
	use:enhance={keep}
>
	<input type="hidden" name="revision" value={item.revision} />
	<input type="hidden" name="spec" value={specJson} />
</form>

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<EditorHeader
		section="Widgets"
		{sectionHref}
		crumbs={crumbsOf(folders, item.folderId)}
		name={item.name}
		itemKey={item.key}
		renameLabel="Rename or describe the widget"
		onrename={canEdit ? () => (renameOpen = true) : undefined}
	>
		{#snippet badges()}
			{#if item.system}<Badge tone="neutral">Built in</Badge>{/if}
			{#if spec.portal}<Badge tone="info">Portal</Badge>{/if}
			{#if item.archived}
				<Badge tone="neutral">Archived</Badge>
			{:else if item.currentVersion}
				<Badge tone="success">Version {item.currentVersion} published</Badge>
			{:else}
				<Badge tone="warning">Not published</Badge>
			{/if}
			{#if item.currentVersion && item.draftChanged && !unsaved}
				<Badge tone="warning">Draft not published</Badge>
			{/if}
		{/snippet}
		{#snippet actions()}
			<TagsButton
				tags={tagging.tags}
				allTags={tagging.allTags}
				canEdit={canManage}
				canManageTags={permissions.includes('tag:manage')}
				noun="widget"
			/>
			<Button variant="secondary" size="sm" onclick={() => (versionsOpen = true)}>
				<History size={15} /> Versions
			</Button>
			<DraftBar
				currentVersion={item.currentVersion}
				draftChanged={item.draftChanged}
				{unsaved}
				{canEdit}
				ondiscard={discard}
				draftForm="draft-form"
				what={`Dashboards and pages show version ${(item.currentVersion ?? 0) + 1} from then on.`}
				badges={false}
			/>
		{/snippet}
		{#snippet menu(close: () => void)}
			{#if canManage}
				<form
					method="POST"
					action={item.archived ? '?/restore' : '?/archive'}
					use:enhance={() => {
						close();
						return keep();
					}}
				>
					<button type="submit" class="{menuItem} {item.archived ? '' : 'text-danger'}">
						{#if item.archived}
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						{:else}
							<Archive size={15} /> Archive
						{/if}
					</button>
				</form>
				{#if item.system}
					<!-- Huxley's built-in widgets (ADR-134) go back to what ships. -->
					<form
						method="POST"
						action="?/reset"
						use:enhance={() => {
							close();
							return keep();
						}}
					>
						<button type="submit" class={menuItem}>
							<RotateCcw size={15} /> Reset to Built-In
						</button>
					</form>
				{:else}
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

	{#if old}
		<div
			class="flex flex-wrap items-center gap-3 border-b border-warning/40 bg-warning/10 px-4 py-2 text-[13px] text-fg"
			role="status"
		>
			<span class="font-semibold">Version {old.version} (read-only)</span>
			<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- the page resolves selfHref -->
			<a href={selfHref} class="font-semibold text-accent hover:underline">Back to the Draft</a>
		</div>
	{/if}

	<div
		class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
	>
		<div class="relative h-[62vh] min-h-[24rem] min-w-0 lg:h-auto lg:min-h-0">
			<div
				class="widget-canvas absolute inset-0 overflow-y-auto bg-surface-sunken"
				role="region"
				aria-label="Widget designer"
			>
				<div class="sticky top-0 z-20 flex flex-wrap justify-end gap-2 px-3 pt-3">
					{#if mode === 'design'}
						<div class="w-40">
							<Select aria-label="Range" bind:value={range} options={RANGES} />
						</div>
						<div class="w-52">
							<Select
								aria-label="Numbers for"
								bind:value={orgId}
								options={[{ value: '', label: 'Everyone you can see' }, ...orgs]}
							/>
						</div>
						<Button variant="secondary" size="sm" onclick={refresh} disabled={loading}>
							<RefreshCw size={14} /> Refresh
						</Button>
					{/if}
					<div
						class="flex overflow-hidden rounded-control border border-border bg-surface shadow-sm"
						role="radiogroup"
						aria-label="Canvas"
					>
						{#each MODES as option (option.value)}
							<button
								type="button"
								role="radio"
								aria-checked={mode === option.value}
								class="flex h-8 items-center gap-1.5 px-2.5 text-[12.5px] font-semibold {mode ===
								option.value
									? 'bg-accent text-white'
									: 'text-fg-muted hover:bg-surface-sunken hover:text-fg'}"
								onclick={() => (mode = option.value)}
							>
								<option.Icon size={14} />
								{option.label}
							</button>
						{/each}
					</div>
				</div>

				<div class="mx-auto mt-3 w-full max-w-5xl px-4 pb-16 sm:px-6">
					{#if mode === 'design'}
						{#if problem}
							<p class="mb-3 rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">
								{problem}
							</p>
						{/if}
						<div class="grid grid-cols-12 gap-4" style="grid-auto-rows: 80px" aria-label="Preview">
							<div style="grid-column: span {size.w}; grid-row: span {size.h}" class="min-w-0">
								<Widget
									title={item.name}
									viz={spec.visual.type}
									answer={result?.answer ?? null}
									problem={result?.problem ?? (problem ? 'See the problem above.' : null)}
									colors={spec.visual.colors}
									format={spec.visual.format}
									thresholds={spec.visual.thresholds}
									svg={result?.svg ?? null}
									fill
								/>
							</div>
						</div>
						<p class="mt-3 text-[12.5px] text-fg-muted">
							Shown at its size when placed: {size.w} of 12 columns, {size.h}
							{size.h === 1 ? 'row' : 'rows'}.
						</p>
					{:else}
						<div class="flex flex-col gap-2">
							<p
								class="rounded-card border border-border bg-surface px-3 py-2 text-[13px] text-fg-muted"
							>
								The widget as its file in packs and Git sync.{canEdit
									? ' Changes here change the draft.'
									: ''}
							</p>
							<CodeEditor
								id="widget-yaml"
								label="Widget YAML"
								language="yaml"
								lines={36}
								readonly={!canEdit}
								bind:value={() => yaml, fromCode}
							/>
							{#if yamlProblem}
								<p class="rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">
									{yamlProblem}
								</p>
							{/if}
						</div>
					{/if}
				</div>
			</div>
		</div>
		<aside
			class="flex min-h-0 flex-col border-t border-border bg-surface lg:border-t-0 lg:border-l"
			aria-label="Side panel"
		>
			<div class="flex border-b border-border px-3" role="tablist" aria-label="Panels">
				{#each [['data', 'Data'], ['visual', 'Visual']] as [value, label] (value)}
					<button
						type="button"
						role="tab"
						aria-selected={panel === value}
						class="-mb-px border-b-2 px-3 py-2.5 text-[13px] font-semibold {panel === value
							? 'border-accent text-fg'
							: 'border-transparent text-fg-muted hover:text-fg'}"
						onclick={() => (panel = value as 'data' | 'visual')}
					>
						{label}
					</button>
				{/each}
			</div>
			<div class="min-h-0 flex-1 overflow-y-auto p-4" role="tabpanel">
				{#if panel === 'data'}
					<DataPanel bind:spec {sources} readonly={!canEdit} />
				{:else}
					<VisualPanel bind:spec readonly={!canEdit} {portalSources} />
				{/if}
				<section class="mt-6 flex flex-col gap-2 border-t border-border pt-4">
					<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">About</h3>
					{#if item.description}
						<p class="text-[13.5px] text-fg-muted">{item.description}</p>
					{/if}
					<p class="text-[13px] text-fg-muted">
						Dashboards, the home page, client pages and the portal place it by its key,
						<code class="font-mono text-xs">{item.key}</code>, here and below.
					</p>
					{#if versions[0]?.pack}
						<p class="text-[13px] text-fg-muted">{fromPack(versions[0].pack)}</p>
					{/if}
				</section>
			</div>
		</aside>
	</div>
</div>

<VersionsDrawer
	bind:open={versionsOpen}
	name={item.name}
	{versions}
	currentVersion={item.currentVersion}
	hrefOf={(version) => `${selfHref}?version=${version}`}
/>

<RenameDialog bind:open={renameOpen} name={item.name} description={item.description} />

<DeleteItemDialog bind:open={deleteOpen} noun="widget" id={item.id} name={item.name} />

<style>
	.widget-canvas {
		background-image: radial-gradient(var(--color-border) 1px, transparent 1px);
		background-size: 20px 20px;
	}
</style>

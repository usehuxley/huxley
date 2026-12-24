<!--
	A report's or report block's editor page (ADR-133): the designer with its
	draft, Save draft and Publish, versions, tags, and (for a record report)
	choosing it for that kind's PDFs.
-->
<script lang="ts">
	import { menuButton } from '#lib/lists/menu.ts';
	import { enhance } from '$app/forms';
	import { untrack } from 'svelte';
	import { Archive, ArchiveRestore, Download, History, Mail, Trash2 } from '@lucide/svelte';
	import { Badge, Button, tray } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import ScheduleDialog from '#lib/dashboards/ScheduleDialog.svelte';
	import DeleteItemDialog from '#lib/lists/DeleteItemDialog.svelte';
	import DraftBar from '#lib/library/DraftBar.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import VersionsDrawer from '#lib/library/VersionsDrawer.svelte';
	import { crumbsOf, toastMessages } from '#lib/library/editor.svelte.ts';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import { fromPack } from '#lib/packs/origin.ts';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import {
		cleanSpec,
		recordLabel,
		sourcesFor,
		type Block,
		type Mode,
		type ReportSpec
	} from './blocks.ts';
	import ReportDesigner from './designer/ReportDesigner.svelte';
	import ReportSettings from './designer/ReportSettings.svelte';

	type Item = components['schemas']['Item'];
	type Version = components['schemas']['ItemVersion'];

	let {
		kind,
		item,
		versions,
		old,
		folders,
		tagging,
		blockKeys,
		defaults,
		permissions,
		form,
		section,
		sectionHref,
		selfHref,
		pdfHref,
		schedule = null,
		samples = {},
		records = []
	}: {
		kind: 'report' | 'block';
		item: Item;
		versions: Version[];
		old: { version: number; spec: unknown } | null;
		folders: { id: string; name: string; parentId: string | null }[];
		tagging: { tags: components['schemas']['Tag'][]; allTags: components['schemas']['Tag'][] };
		blockKeys: { value: string; label: string }[];
		defaults: components['schemas']['RecordReport'] | null;
		permissions: string[];
		form:
			{ message?: string; spec?: string; schedule?: string; scheduled?: string } | null | undefined;
		section: string;
		sectionHref: string;
		selfHref: string;
		pdfHref?: string;
		/** Who can be emailed, when the caller can schedule it (a data report). */
		schedule?: { me: string; teams: components['schemas']['AudienceOption'][] } | null;
		/** A made-up record of each kind that has one, by kind: previewed and its fields listed. */
		samples?: Record<string, unknown>;
		/** Recent records of the report's kind to preview with. */
		records?: { value: string; label: string }[];
	} = $props();

	let inBlock = $derived(kind === 'block');
	let canManage = $derived(permissions.includes('report:manage'));
	let canEdit = $derived(canManage && !item.archived && !old);
	let noun = $derived(inBlock ? 'report block' : 'report');

	$effect(() => {
		tray.open({
			key: `${kind}:${item.id}`,
			kind: 'other',
			href: selfHref,
			title: item.name,
			subtitle: inBlock ? 'Report block' : 'Report'
		});
	});
	toastMessages(() => form);

	const fromDraft = (): ReportSpec =>
		JSON.parse(
			form && typeof form.spec === 'string'
				? form.spec
				: JSON.stringify(old ? old.spec : item.draft)
		) as ReportSpec;
	let spec = $state<ReportSpec>(fromDraft());
	// The saved draft changed (a save, another version): start from it again.
	let savedAt = $state(untrack(() => item.revision));
	$effect(() => {
		if (item.revision !== savedAt) {
			savedAt = item.revision;
			spec = fromDraft();
		}
	});
	let specJson = $derived(JSON.stringify(cleanSpec(spec)));
	let unsaved = $derived(!old && specJson !== JSON.stringify(cleanSpec(item.draft)));
	const kept = keepUnsaved({
		key: () => `${kind}:${item.id}`,
		revision: () => item.revision,
		unsaved: () => unsaved,
		value: () => specJson,
		restore: (v) => (spec = JSON.parse(v) as ReportSpec)
	});
	function discard() {
		spec = JSON.parse(JSON.stringify(item.draft)) as ReportSpec;
		kept.discard();
	}

	let mode = $state<Mode>(untrack(() => (spec.blocks ? 'design' : 'code')));
	let params = $state<Record<string, string>>({});
	let recordId = $state('');
	let preview = $state({ pages: [] as string[], template: '', problem: '', loading: false });
	let asked = 0;
	async function refresh() {
		const n = ++asked;
		preview.loading = true;
		try {
			const res = await fetch('/reports/preview', {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({
					orgId: item.orgId,
					block: inBlock,
					spec: cleanSpec(spec),
					params: Object.fromEntries(Object.entries(params).filter(([, v]) => v !== '')),
					recordId: recordId.trim() || null
				})
			});
			const body = (await res.json()) as {
				pages?: string[];
				template?: string;
				detail?: string;
				title?: string;
				errors?: { pointer: string; message: string }[];
			};
			if (n !== asked) return;
			if (res.ok) {
				preview.pages = body.pages ?? [];
				preview.template = body.template ?? '';
				preview.problem = '';
			} else {
				const field = body.errors?.[0];
				preview.problem = field
					? `${field.pointer}: ${field.message}`
					: (body.detail ?? body.title ?? 'Could not render it.');
			}
		} catch {
			if (n === asked) preview.problem = 'Could not render it.';
		} finally {
			if (n === asked) preview.loading = false;
		}
	}
	function toCode() {
		if (!preview.template) return;
		spec.template = preview.template;
		spec.blocks = null;
		mode = 'code';
	}
	let scheduling = $state(false);
	$effect(() => {
		if (form?.schedule || form?.scheduled) scheduling = true;
	});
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
	const keep =
		() =>
		async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) =>
			update({ reset: false });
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
		{section}
		{sectionHref}
		crumbs={crumbsOf(folders, item.folderId)}
		name={item.name}
		itemKey={item.key}
		renameLabel="Rename or describe the {noun}"
		onrename={canEdit ? () => (renameOpen = true) : undefined}
	>
		{#snippet badges()}
			{#if !inBlock}<Badge tone="neutral">{recordLabel(spec.record)}</Badge>{/if}
			{#if item.system}<Badge tone="neutral">Built in</Badge>{/if}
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
				{noun}
			/>
			{#if pdfHref && item.currentVersion && !spec.record}
				<Button variant="secondary" size="sm" href={pdfHref}>
					<Download size={15} /> Download PDF
				</Button>
			{/if}
			{#if schedule && item.currentVersion && !spec.record && !item.archived}
				<Button variant="secondary" size="sm" onclick={() => (scheduling = true)}>
					<Mail size={15} /> Email Regularly
				</Button>
			{/if}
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
				what={inBlock
					? `Reports include version ${(item.currentVersion ?? 0) + 1} from then on.`
					: `Downloads and deliveries use version ${(item.currentVersion ?? 0) + 1} from then on.`}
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
					<button type="submit" class={menuButton(item.archived ? 'default' : 'archive')}>
						{#if item.archived}
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						{:else}
							<Archive size={15} /> Archive
						{/if}
					</button>
				</form>
				{#if !item.system}
					<button
						type="button"
						class={menuButton('delete')}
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

	<ReportDesigner
		bind:blocks={() => spec.blocks ?? null, (v: Block[] | null) => (spec.blocks = v)}
		bind:template={() => spec.template ?? null, (v: string | null) => (spec.template = v)}
		bind:mode
		readonly={!canEdit}
		{inBlock}
		{blockKeys}
		sources={sourcesFor(spec)}
		{preview}
		onrefresh={refresh}
		ontocode={toCode}
	>
		{#snippet overview()}
			<ReportSettings
				bind:spec
				bind:params
				bind:recordId
				sample={spec.record ? (samples[spec.record] ?? null) : null}
				{records}
				readonly={!canEdit}
				{inBlock}
				kicker={inBlock ? 'Report block' : 'Report'}
			>
				{#snippet about()}
					<section class="flex flex-col gap-2">
						<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">About</h3>
						{#if item.description}
							<p class="text-[13.5px] text-fg-muted">{item.description}</p>
						{:else if canEdit}
							<p class="text-[13.5px] text-fg-subtle">No description.</p>
						{/if}
						{#if inBlock}
							<p class="text-[13px] text-fg-muted">
								Reports include it with a Report Block block, or in code with
								<code class="font-mono text-xs">{`{% include "block:${item.key}" %}`}</code>.
							</p>
						{/if}
						{#if versions[0]?.pack}
							<p class="text-[13px] text-fg-muted">{fromPack(versions[0].pack)}</p>
						{/if}
					</section>
					{#if defaults}
						<section class="flex flex-col gap-2" aria-label="Record PDFs">
							<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">
								{defaults.label} PDFs
							</h3>
							{#if defaults.chosen?.reportId === item.id}
								<p class="text-[13px] text-fg-muted">
									{defaults.label} PDFs here and below use this report.
								</p>
								{#if canManage && defaults.here}
									<form method="POST" action="?/useBuiltin" use:enhance={keep}>
										<input type="hidden" name="record" value={defaults.record} />
										<input type="hidden" name="orgId" value={item.orgId} />
										<Button type="submit" variant="secondary" size="sm">
											Use the Built-in One
										</Button>
									</form>
								{/if}
							{:else}
								<p class="text-[13px] text-fg-muted">
									{defaults.label} PDFs here use {defaults.chosen
										? defaults.chosen.reportName
										: 'the built-in report'}.
								</p>
								{#if canManage && item.currentVersion && !item.archived}
									<form method="POST" action="?/useForRecords" use:enhance={keep}>
										<input type="hidden" name="record" value={defaults.record} />
										<input type="hidden" name="orgId" value={item.orgId} />
										<Button type="submit" variant="secondary" size="sm">
											Use for {defaults.label} PDFs
										</Button>
									</form>
								{/if}
							{/if}
						</section>
					{/if}
				{/snippet}
			</ReportSettings>
		{/snippet}
	</ReportDesigner>
</div>

<VersionsDrawer
	bind:open={versionsOpen}
	name={item.name}
	{versions}
	currentVersion={item.currentVersion}
	hrefOf={(version) => `${selfHref}?version=${version}`}
/>

<RenameDialog bind:open={renameOpen} name={item.name} description={item.description} />

<DeleteItemDialog bind:open={deleteOpen} {noun} id={item.id} name={item.name} />

{#if schedule}
	<ScheduleDialog
		bind:open={scheduling}
		me={schedule.me}
		teams={schedule.teams}
		formats={[{ value: 'pdf', label: 'PDF' }]}
		problem={form?.schedule ?? null}
		scheduled={form?.scheduled ?? null}
	/>
{/if}

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { menuButton } from '#lib/lists/menu.ts';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import {
		Archive,
		ArchiveRestore,
		Check,
		ChevronRight,
		Clock,
		Code,
		Copy,
		Ellipsis,
		History,
		Pencil,
		PencilRuler,
		Play,
		TriangleAlert,
		Trash2,
		UserRound
	} from '@lucide/svelte';
	import DeleteItemDialog from '#lib/lists/DeleteItemDialog.svelte';
	import CanvasModes from '#lib/library/CanvasModes.svelte';
	import { Popover } from 'bits-ui';
	import {
		Badge,
		Button,
		CodeEditor,
		Dialog,
		Drawer,
		Field,
		Input,
		Select,
		toast,
		tray
	} from '@usehuxley/ui';
	import { fromPack } from '#lib/packs/origin.ts';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import InterfaceChanges from '#lib/workflows/InterfaceChanges.svelte';
	import { lintJson, lintWorkflowYaml } from '#lib/workflows/yaml-lint.ts';
	import RunStatusBadge from '#lib/workflows/RunStatusBadge.svelte';
	import type { Path } from '#lib/workflows/editor/catalog.ts';
	import type { Insert } from '#lib/workflows/editor/layout.ts';
	import type { McpToolList } from '#lib/workflows/editor/context.ts';
	import VisualEditor from '#lib/workflows/editor/VisualEditor.svelte';
	import StandingApprovals from '#lib/agents/StandingApprovals.svelte';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let workflow = $derived(data.workflow);

	$effect(() => {
		tray.open({
			key: `workflow:${workflow.id}`,
			kind: 'workflow',
			href: `/workflows/${workflow.id}`,
			title: workflow.name,
			subtitle: 'Workflow'
		});
	});
	let granted = $derived(data.user.grantedPermissions);
	let canWrite = $derived(granted.includes('workflow:write'));
	let canPublish = $derived(granted.includes('workflow:publish'));
	let canRun = $derived(granted.includes('workflow:run'));
	let archived = $derived(workflow.status === 'archived');
	let canAssignRunAs = $derived(canPublish && granted.includes('service_account:manage'));
	let editable = $derived(canWrite && !archived);
	let runAsOptions = $derived([
		{ value: '', label: 'No identity' },
		...data.serviceAccounts.map((a) => ({ value: a.id, label: a.name }))
	]);
	let nextVersion = $derived((workflow.currentVersion ?? 0) + 1);
	let problems = $derived(workflow.diagnostics.length);

	// Where it's filed, for the breadcrumb.
	let crumbs = $derived.by(() => {
		const out: { id: string; name: string }[] = [];
		let at = data.folders.find((f) => f.id === workflow.folderId);
		while (at) {
			out.unshift({ id: at.id, name: at.name });
			const parent = at.parentId;
			at = parent ? data.folders.find((f) => f.id === parent) : undefined;
		}
		return out;
	});

	async function previewExpression(expression: unknown) {
		const response = await fetch(resolve('/(app)/workflows/[id]/preview', { id: workflow.id }), {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ expression })
		});
		return (await response.json()) as { value?: unknown; error?: string | null };
	}
	async function listMcpTools(
		server: string,
		connection: string | undefined,
		refresh: boolean,
		cachedOnly = false
	) {
		const query = new URLSearchParams({
			orgId: workflow.orgId,
			server,
			...(connection ? { connection } : {}),
			...(refresh ? { refresh: 'true' } : {}),
			...(cachedOnly ? { cached: 'true' } : {})
		});
		const response = await fetch(
			`${resolve('/(app)/workflows/[id]/mcp-tools', { id: workflow.id })}?${query}`
		);
		return (await response.json()) as McpToolList;
	}
	async function checkDocument(document: unknown) {
		const response = await fetch(resolve('/(app)/workflows/[id]/check', { id: workflow.id }), {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ document })
		});
		if (!response.ok) return [];
		return ((await response.json()) as { problems: { path: string; message: string }[] }).problems;
	}

	// Keep unsaved edits when a save fails; take the server's copy otherwise.
	let yaml = $state('');
	let edited = $state(false);
	$effect(() => {
		if (form && 'yaml' in form && typeof form.yaml === 'string') yaml = form.yaml;
		else if (!edited) yaml = data.yaml;
	});
	let inputs = $state('{}');

	// Visual and YAML edit the same draft; switching needs the other saved.
	let mode = $state<'visual' | 'yaml'>('visual');
	let visualDirty = $state(false);
	let visualDocument = $state<Record<string, unknown>>();
	let unsaved = $derived(edited || visualDirty);
	// Leaving the page keeps the edits (YAML or visual); they're back when it
	// opens again. `restoredDoc` seeds the visual editor; Discard redraws it.
	let restoredDoc = $state<Record<string, unknown>>();
	let discards = $state(0);
	const kept = keepUnsaved<{ yaml?: string; document?: Record<string, unknown> }>({
		key: () => `workflow:${workflow.id}`,
		revision: () => workflow.revision,
		unsaved: () => unsaved,
		value: () => (edited ? { yaml } : { document: visualDocument }),
		restore: (v) => {
			if (typeof v.yaml === 'string') {
				mode = 'yaml';
				yaml = v.yaml;
				edited = true;
			} else if (v.document) {
				mode = 'visual';
				restoredDoc = v.document;
			}
		}
	});
	function discard() {
		edited = false;
		yaml = data.yaml;
		restoredDoc = undefined;
		visualDirty = false;
		discards += 1;
		kept.discard();
	}
	let selected = $state<Path | null>(null);
	let picking = $state<Insert | null>(null);
	let saveForm = $state<HTMLFormElement>();

	let runOpen = $state(false);
	let publishOpen = $state(false);
	let runsOpen = $state(false);
	let versionsOpen = $state(false);
	let runAsOpen = $state(false);
	let templateOpen = $state(false);
	let archiveOpen = $state(false);
	let detailsOpen = $state(false);
	let moreOpen = $state(false);
	let deleteOpen = $state(false);

	const notify: SubmitFunction = ({ action }) => {
		return async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				edited = false;
				visualDirty = false;
				restoredDoc = undefined;
				// The dialog that asked is done.
				if (action.search.includes('/publish')) publishOpen = false;
				if (action.search.includes('/runAs')) runAsOpen = false;
				if (action.search.includes('/saveTemplate')) templateOpen = false;
				if (action.search.includes('/archive')) archiveOpen = false;
				if (action.search.includes('/details')) detailsOpen = false;
			}
			if ((result.type === 'success' || result.type === 'failure') && result.data?.message) {
				toast.push({
					title: String(result.data.message),
					tone: result.type === 'success' ? 'success' : 'danger'
				});
			}
		};
	};

	// What publishing the saved draft would change, and whom it breaks.
	let impact = $derived(data.impact);
	let breakingCallers = $derived(
		impact?.breaking ? impact.callers.filter((c) => c.problems.length > 0) : []
	);
	let confirmed = $state(false);
	// A new draft (or a publish) asks again.
	$effect(() => {
		void impact;
		confirmed = false;
	});

	function when(value: string | null | undefined): string {
		return value ? new Date(value).toLocaleString() : '';
	}
	function onkeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && editable) {
			e.preventDefault();
			if (unsaved) saveForm?.requestSubmit();
		}
	}
</script>

<PageTitle title={`${workflow.name} · Workflows`} />

<svelte:window {onkeydown} />

<!-- On wide screens it fills the viewport under the top bar exactly (a fixed
	height, not flex-grow, which would let the side panel stretch the page). -->
<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<header
		class="flex flex-wrap items-center gap-x-5 gap-y-3 border-b border-border bg-surface px-4 pt-2.5 pb-3 md:px-[18px]"
	>
		<div class="min-w-0 flex-[1_1_22rem]">
			<nav aria-label="Breadcrumb" class="flex flex-wrap items-center gap-0.5 text-[13px]">
				<a
					href={resolve('/(app)/workflows')}
					class="rounded px-1 py-0.5 font-semibold text-fg-subtle hover:bg-surface-sunken hover:text-accent"
				>
					Workflows
				</a>
				{#each crumbs as crumb (crumb.id)}
					<ChevronRight size={13} class="text-fg-subtle" />
					<!-- eslint-disable svelte/no-navigation-without-resolve -- resolve() plus a query string -->
					<a
						href={`${resolve('/(app)/workflows')}?folder=${crumb.id}`}
						class="rounded px-1 py-0.5 font-semibold text-fg-subtle hover:bg-surface-sunken hover:text-accent"
					>
						{crumb.name}
					</a>
					<!-- eslint-enable svelte/no-navigation-without-resolve -->
				{/each}
			</nav>
			<div class="flex flex-wrap items-center gap-2">
				<h1 class="mr-0.5 text-[21px] leading-tight font-extrabold tracking-tight text-fg">
					{workflow.name}
				</h1>
				{#if editable}
					<button
						type="button"
						class="grid size-7 place-items-center rounded-control text-fg-subtle hover:bg-surface-sunken hover:text-fg"
						aria-label="Rename or describe the workflow"
						title="Name and Description"
						onclick={() => (detailsOpen = true)}
					>
						<Pencil size={14} />
					</button>
				{/if}
				<code class="rounded bg-surface-sunken px-1.5 py-0.5 font-mono text-xs text-fg">
					{workflow.key}
				</code>
				{#if archived}
					<Badge tone="neutral">Archived</Badge>
				{:else if workflow.currentVersion}
					<Badge tone="success">Version {workflow.currentVersion} published</Badge>
				{:else}
					<Badge tone="warning">Not published</Badge>
				{/if}
				{#if problems > 0}
					<button
						type="button"
						class="inline-flex h-[22px] items-center gap-1 rounded-full bg-warning/15 px-2 text-xs font-semibold text-warning"
						title="Show the problems"
						onclick={() => {
							mode = edited ? 'yaml' : mode;
							selected = null;
							picking = null;
						}}
					>
						<TriangleAlert size={13} />
						{problems} Problem{problems === 1 ? '' : 's'}
					</button>
				{/if}
			</div>
		</div>

		<div class="flex flex-wrap items-center gap-2">
			<Button variant="secondary" size="sm" onclick={() => (runsOpen = true)}>
				<Clock size={15} /> Runs
			</Button>
			<TagsButton
				tags={data.tagging.tags}
				allTags={data.tagging.allTags}
				canEdit={canWrite}
				canManageTags={granted.includes('tag:manage')}
				noun="workflow"
			/>
			<Button variant="secondary" size="sm" onclick={() => (versionsOpen = true)}>
				<History size={15} /> Versions
			</Button>
			{#if editable}
				<span class="mx-0.5 h-[22px] w-px bg-border" aria-hidden="true"></span>
				{#if unsaved}
					<span class="inline-flex items-center gap-1.5 text-[12.5px] font-semibold text-warning">
						<span class="size-1.5 rounded-full bg-warning"></span> Unsaved changes
					</span>
					<Button size="sm" variant="ghost" onclick={discard}>Discard</Button>
				{/if}
				<Button
					size="sm"
					variant={unsaved ? 'primary' : 'secondary'}
					disabled={!unsaved}
					onclick={() => saveForm?.requestSubmit()}
				>
					{#if unsaved}Save Draft{:else}<Check size={15} /> Saved{/if}
				</Button>
			{/if}
			{#if !archived && (canRun || canWrite)}
				<Button variant="secondary" size="sm" onclick={() => (runOpen = true)}>
					<Play size={15} /> Run
				</Button>
			{/if}
			{#if canPublish && !archived}
				<Button size="sm" variant="primary" onclick={() => (publishOpen = true)}>
					Publish v{nextVersion}
				</Button>
			{/if}
			<Popover.Root bind:open={moreOpen}>
				<Popover.Trigger
					class="grid size-9 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
					aria-label="More"
				>
					<Ellipsis size={18} />
				</Popover.Trigger>
				<Popover.Portal>
					<Popover.Content
						align="end"
						sideOffset={6}
						class="z-50 flex min-w-60 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay"
					>
						<button
							type="button"
							class="flex items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] text-fg hover:bg-surface-sunken"
							onclick={() => {
								moreOpen = false;
								runAsOpen = true;
							}}
						>
							<UserRound size={15} class="text-fg-subtle" /> Runs As…
							<span class="ml-auto text-xs text-fg-subtle">
								{workflow.runAsName ?? 'No identity'}
							</span>
						</button>
						{#if canPublish}
							<button
								type="button"
								class="flex items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] text-fg hover:bg-surface-sunken"
								onclick={() => {
									moreOpen = false;
									templateOpen = true;
								}}
							>
								<Copy size={15} class="text-fg-subtle" /> Save as Template…
							</button>
							{#if archived}
								<form method="POST" action="?/restore" use:enhance={notify}>
									<button
										type="submit"
										class="flex w-full items-center gap-2.5 rounded-control px-2 py-1.5 text-left text-[13px] text-fg hover:bg-surface-sunken"
									>
										<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
									</button>
								</form>
							{:else}
								<button
									type="button"
									class={menuButton('archive')}
									onclick={() => {
										moreOpen = false;
										archiveOpen = true;
									}}
								>
									<Archive size={15} /> Archive…
								</button>
							{/if}
							{#if !workflow.system}
								<button
									type="button"
									class={menuButton('delete')}
									onclick={() => {
										moreOpen = false;
										deleteOpen = true;
									}}
								>
									<Trash2 size={15} /> Delete…
								</button>
							{/if}
						{/if}
					</Popover.Content>
				</Popover.Portal>
			</Popover.Root>
		</div>
	</header>

	{#if archived}
		<div
			class="flex flex-wrap items-center gap-3 border-b border-warning/40 bg-warning/10 px-4 py-2 text-sm font-medium text-fg md:px-[18px]"
			role="status"
		>
			Archived. It no longer runs or answers its webhooks.
			{#if canPublish}
				<form method="POST" action="?/restore" use:enhance={notify}>
					<Button type="submit" variant="secondary" size="sm">Restore</Button>
				</form>
			{/if}
		</div>
	{/if}

	{#if mode === 'visual'}
		<!-- The editor sits beside its save form, not in it: its side panel
		     has forms of its own (standing approvals), and forms don't nest. -->
		<form
			bind:this={saveForm}
			method="POST"
			action="?/saveDocument"
			class="hidden"
			use:enhance={notify}
		>
			<input type="hidden" name="revision" value={workflow.revision} />
			<input type="hidden" name="document" value={JSON.stringify(visualDocument ?? {})} />
		</form>
		<div class="flex min-h-0 flex-1 flex-col">
			{#key discards}
				<VisualEditor
					initial={restoredDoc}
					preview={canWrite ? previewExpression : undefined}
					check={canWrite ? checkDocument : undefined}
					draft={workflow.draft}
					diagnostics={workflow.diagnostics}
					readonly={!editable}
					bind:dirty={visualDirty}
					bind:document={visualDocument}
					bind:selected
					bind:picking
					actions={data.actions}
					agentScripts={data.agentScripts}
					vaultItems={data.vaultItems}
					orgId={workflow.orgId}
					mcpServers={data.mcpServers}
					storages={data.storages}
					mcpTools={canWrite ? listMcpTools : undefined}
					modules={data.user.activeModules}
					{overview}
					corner={modes}
				/>
			{/key}
		</div>
	{:else}
		<div
			class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
		>
			<form
				bind:this={saveForm}
				method="POST"
				action="?/save"
				class="flex min-h-[28rem] min-w-0 flex-col bg-surface lg:min-h-0"
				use:enhance={notify}
			>
				<input type="hidden" name="revision" value={workflow.revision} />
				<div class="flex justify-end px-3 pt-3">{@render modes()}</div>
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						id="yaml"
						name="yaml"
						label="Workflow YAML"
						language="yaml"
						lines={40}
						fill
						bind:value={yaml}
						onchange={() => (edited = true)}
						readonly={!editable}
						lint={canWrite ? (text: string) => lintWorkflowYaml(text, checkDocument) : undefined}
					/>
				</div>
				{#if problems > 0}
					<div
						class="max-h-40 overflow-y-auto border-t border-warning/40 bg-warning/10 px-4 py-2.5"
						role="status"
					>
						<p class="text-sm font-semibold text-fg">
							{problems} problem{problems === 1 ? '' : 's'} to fix before publishing
						</p>
						<ul class="mt-1 flex flex-col gap-0.5" aria-label="Problems">
							{#each workflow.diagnostics as problem, i (i)}
								<li class="text-sm text-fg-muted">
									{#if problem.path}<code class="text-fg">{problem.path}</code>:
									{/if}{problem.message}
								</li>
							{/each}
						</ul>
					</div>
				{/if}
			</form>
			<aside
				class="flex min-h-0 flex-col gap-5 overflow-y-auto border-t border-border bg-surface px-[18px] pt-4 pb-5 lg:border-t-0 lg:border-l"
				aria-label="Side panel"
			>
				{@render overview()}
			</aside>
		</div>
	{/if}
</div>

{#snippet modes()}
	<CanvasModes
		bind:value={mode}
		options={[
			{
				value: 'visual',
				label: 'Design',
				Icon: PencilRuler,
				disabled: edited,
				title: edited ? 'Save the draft first' : undefined
			},
			{
				value: 'yaml',
				label: 'Code',
				Icon: Code,
				disabled: visualDirty,
				title: visualDirty ? 'Save the draft first' : undefined
			}
		]}
	/>
{/snippet}

{#snippet sectionTitle(text: string, action?: { label: string; onclick: () => void })}
	<div class="flex items-center">
		<h3 class="text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">{text}</h3>
		{#if action}
			<button
				type="button"
				class="ml-auto text-[13px] font-semibold text-accent hover:underline"
				onclick={action.onclick}
			>
				{action.label}
			</button>
		{/if}
	</div>
{/snippet}

{#snippet overview()}
	<div>
		<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Workflow</p>
		<h2 class="text-[17px] font-extrabold tracking-tight text-fg">Overview</h2>
		<p class="mt-0.5 text-[12.5px] text-fg-muted">
			{mode === 'visual'
				? 'Select a step to edit it, or add one with +. Select Start to change what starts the workflow.'
				: 'The draft as YAML. Saving keeps it as a draft; publishing makes it the version that runs.'}
		</p>
	</div>

	<section class="flex flex-col gap-2">
		{@render sectionTitle('About')}
		{#if workflow.description}
			<p class="text-[13.5px] text-fg-muted">{workflow.description}</p>
		{:else if editable}
			<p class="text-[13.5px] text-fg-subtle">No description.</p>
		{/if}
		{#if editable}
			<div>
				<button
					type="button"
					class="text-[13px] font-semibold text-accent hover:underline"
					onclick={() => (detailsOpen = true)}
				>
					Edit Name and Description
				</button>
			</div>
		{/if}
		<dl class="grid grid-cols-[6rem_minmax(0,1fr)] gap-y-1.5 text-[13.5px]">
			<dt class="text-fg-subtle">Runs as</dt>
			<dd class="text-fg">
				{workflow.runAsName ?? 'No identity'}
				<button
					type="button"
					class="ml-1 font-semibold text-accent hover:underline"
					onclick={() => (runAsOpen = true)}
				>
					{canAssignRunAs ? 'Change' : 'Details'}
				</button>
			</dd>
			{#if workflow.draftPack}
				<dt class="text-fg-subtle">Draft</dt>
				<dd class="text-fg">{fromPack(workflow.draftPack)}</dd>
			{/if}
		</dl>
	</section>

	<section class="flex flex-col gap-2">
		{@render sectionTitle(
			workflow.currentVersion
				? `Live triggers · version ${workflow.currentVersion}`
				: 'Live triggers'
		)}
		{#if data.triggers.length === 0}
			<p class="text-[13px] text-fg-muted">
				{workflow.currentVersion ? 'Started by hand only.' : 'Publish to activate triggers.'}
			</p>
		{:else}
			<ul
				class="flex flex-col divide-y divide-border rounded-card border border-border"
				aria-label="Published triggers"
			>
				{#each data.triggers as trigger (trigger.triggerId)}
					<li class="flex flex-col gap-1 px-3 py-2.5 text-[13px]">
						<span class="flex items-center gap-2">
							<span class="font-semibold text-fg">{trigger.triggerId}</span>
							<span class="text-fg-subtle">({trigger.type})</span>
							<span class="ml-auto">
								{#if !trigger.enabled}<Badge tone="neutral">Off</Badge>
								{:else if trigger.lastError}<Badge tone="danger">Failing</Badge>
								{:else}<Badge tone="success">On</Badge>{/if}
							</span>
						</span>
						{#if trigger.publicId}
							<span class="font-mono text-xs break-all text-fg-muted">
								POST {data.publicUrl}/hooks/{trigger.publicId}
							</span>
						{/if}
						{#if trigger.nextRunAt}
							<span class="text-xs text-fg-muted">
								{trigger.type === 'poll' ? 'Next check' : 'Next run'}
								{when(trigger.nextRunAt)}
							</span>
						{/if}
						{#if trigger.lastError}
							<span class="text-xs text-danger" role="alert">
								Last check failed: {trigger.lastError}
							</span>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</section>

	{#if data.standing}
		<StandingApprovals list={data.standing} workflowId={workflow.id} />
	{/if}

	<section class="flex flex-col gap-2">
		{@render sectionTitle('Recent runs', { label: 'All runs', onclick: () => (runsOpen = true) })}
		{#if data.runs.length === 0}
			<p class="text-[13px] text-fg-muted">No runs yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Recent runs">
				{#each data.runs.slice(0, 4) as run (run.id)}
					{@render runRow(run)}
				{/each}
			</ul>
		{/if}
	</section>

	<section class="flex flex-col gap-2">
		{@render sectionTitle('Versions', {
			label: 'History',
			onclick: () => (versionsOpen = true)
		})}
		<p class="text-[13px] text-fg-muted">
			{#if data.versions.length > 0}
				Latest: version {data.versions[0].version}, from {when(data.versions[0].publishedAt)}.
			{:else}
				Not published yet.
			{/if}
		</p>
	</section>
{/snippet}

{#snippet runRow(run: (typeof data.runs)[number])}
	<li class="flex items-center justify-between gap-3 py-2 text-[13px]">
		<a href={resolve('/(app)/runs/[id]', { id: run.id })} class="text-fg hover:underline">
			{when(run.createdAt)}
		</a>
		<span class="flex items-center gap-2 text-xs text-fg-muted">
			{run.workflowVersion ? `v${run.workflowVersion}` : 'test'} · {run.triggerType}
			<RunStatusBadge status={run.status} />
		</span>
	</li>
{/snippet}

<!-- Save first: test runs and publishing use the saved draft. -->
<Dialog
	bind:open={runOpen}
	title="Run {workflow.name}"
	description="Runs started here act as you. A test run uses the saved draft."
>
	<form method="POST" action="?/run" class="flex flex-col gap-3" id="run-form" use:enhance>
		<CodeEditor
			id="inputs"
			name="inputs"
			label="Inputs"
			language="json"
			lines={8}
			bind:value={inputs}
			lint={lintJson}
		/>
		{#if unsaved && canWrite}
			<p class="text-sm text-warning">Save the draft first to test your changes.</p>
		{:else if problems > 0 && canWrite}
			<p class="text-sm text-fg-muted">
				Fix {problems} problem{problems === 1 ? '' : 's'} to test the draft.
			</p>
		{/if}
		{#if form && 'runMessage' in form && form.runMessage}
			<p class="text-sm text-danger" role="alert">{form.runMessage}</p>
		{/if}
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (runOpen = false)}>Cancel</Button>
		{#if canWrite}
			<Button
				type="submit"
				form="run-form"
				name="test"
				value="true"
				variant="secondary"
				disabled={problems > 0 || unsaved}
			>
				Test Run the Draft
			</Button>
		{/if}
		{#if canRun}
			<Button type="submit" form="run-form" variant="primary" disabled={!workflow.currentVersion}>
				<Play size={15} /> Run Version {workflow.currentVersion ?? '—'}
			</Button>
		{/if}
	{/snippet}
</Dialog>

<Dialog
	bind:open={publishOpen}
	title="Publish Version {nextVersion}"
	description={workflow.currentVersion
		? `Replaces version ${workflow.currentVersion} for every trigger.`
		: 'Its triggers start once it is published.'}
	size="wide"
>
	<form
		method="POST"
		action="?/publish"
		class="flex flex-col gap-4"
		id="publish-form"
		use:enhance={notify}
	>
		{#if unsaved}
			<div
				class="flex flex-wrap items-center gap-3 rounded-card bg-warning/10 px-3 py-2.5 text-sm font-medium text-fg"
			>
				<TriangleAlert size={16} class="text-warning" />
				<span class="flex-1">Save the draft first: publishing uses the saved draft.</span>
				<Button variant="secondary" size="sm" onclick={() => saveForm?.requestSubmit()}>
					Save Now
				</Button>
			</div>
		{:else if problems > 0}
			<div class="rounded-card bg-warning/10 px-3 py-2.5 text-sm text-fg">
				<p class="font-medium">
					Fix {problems} problem{problems === 1 ? '' : 's'} before publishing:
				</p>
				<ul class="mt-1 ml-4 list-disc">
					{#each workflow.diagnostics as problem, i (i)}
						<li>
							{#if problem.path}<code>{problem.path}</code>:
							{/if}{problem.message}
						</li>
					{/each}
				</ul>
			</div>
		{/if}
		{#if impact?.against && !unsaved}
			<section class="flex flex-col gap-2" aria-label="What publishing changes">
				{#if impact.changes.length === 0}
					<p class="text-sm text-fg-muted">
						Inputs and outputs are the same as version {impact.against}.
					</p>
				{:else}
					<p class="text-sm font-medium text-fg">
						Changes to inputs and outputs since version {impact.against}
					</p>
					<InterfaceChanges changes={impact.changes} />
					{#if impact.breaking}
						{#if impact.callers.length === 0}
							<p class="text-sm text-fg-muted">No published workflow you can see calls this one.</p>
						{:else}
							<p class="text-sm font-medium text-fg">Workflows that call this one</p>
							<ul class="flex flex-col gap-2" aria-label="Callers">
								{#each impact.callers as caller (caller.workflowId)}
									<li class="text-sm">
										<a
											href={resolve('/(app)/workflows/[id]', { id: caller.workflowId })}
											class="text-accent hover:underline"
										>
											{caller.name}
										</a>
										<span class="text-fg-muted">
											· {caller.orgName} · version {caller.version}
										</span>
										{#if caller.problems.length > 0}
											<ul class="mt-1 ml-4 list-disc text-danger">
												{#each caller.problems as problem (problem)}
													<li>
														{#each problem.split('`') as part, i (i)}{#if i % 2}<code>
																	{part}
																</code>{:else}{part}{/if}{/each}
													</li>
												{/each}
											</ul>
										{:else}
											<p class="text-xs text-fg-muted">Nothing found that breaks.</p>
										{/if}
									</li>
								{/each}
							</ul>
						{/if}
					{/if}
				{/if}
			</section>
		{/if}
		<Field label="Release notes" for="notes" hint="Optional">
			<Input id="notes" name="notes" maxlength={500} />
		</Field>
		{#if breakingCallers.length > 0 && !unsaved}
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" bind:checked={confirmed} />
				Publish anyway: I'll update the workflows that call it
			</label>
		{/if}
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (publishOpen = false)}>Cancel</Button>
		<Button
			type="submit"
			form="publish-form"
			variant="primary"
			disabled={unsaved || problems > 0 || (breakingCallers.length > 0 && !confirmed)}
		>
			Publish Version {nextVersion}
		</Button>
	{/snippet}
</Dialog>

<Drawer bind:open={runsOpen} title="Recent Runs" description={workflow.name}>
	{#if data.runs.length === 0}
		<p class="text-sm text-fg-muted">No runs yet.</p>
	{:else}
		<ul class="flex flex-col divide-y divide-border" aria-label="All recent runs">
			{#each data.runs as run (run.id)}
				{@render runRow(run)}
			{/each}
		</ul>
	{/if}
	{#snippet footer()}
		<a
			href={resolve('/(app)/runs')}
			class="mr-auto text-sm font-semibold text-accent hover:underline"
		>
			Open Runs
		</a>
		<Button variant="primary" onclick={() => (runsOpen = false)}>Done</Button>
	{/snippet}
</Drawer>

<Drawer
	bind:open={versionsOpen}
	title="Versions"
	description="{workflow.name} · {data.versions.length} published"
>
	{#if data.versions.length === 0}
		<p class="text-sm text-fg-muted">Not published yet.</p>
	{:else}
		<a
			href={resolve('/(app)/workflows/[id]/compare', { id: workflow.id })}
			class="text-sm font-semibold text-accent hover:underline"
		>
			Compare Versions
		</a>
		<ul class="mt-2 flex flex-col">
			{#each data.versions as version (version.version)}
				<li class="flex flex-col gap-1 border-t border-border py-3 text-sm">
					<p class="flex flex-wrap items-center gap-2">
						<span class="font-semibold text-fg">Version {version.version}</span>
						{#if version.version === workflow.currentVersion}<Badge tone="success">Live</Badge>{/if}
						{#if version.breaking}<Badge tone="danger">Breaking</Badge>{/if}
						<span class="ml-auto text-xs text-fg-subtle">{when(version.publishedAt)}</span>
					</p>
					{#if version.pack}<p class="text-xs text-fg-muted">{fromPack(version.pack)}</p>{/if}
					{#if version.notes}<p class="text-fg-muted">{version.notes}</p>{/if}
					{#if version.changes.length > 0}
						<InterfaceChanges
							changes={version.changes}
							label="Version {version.version} interface changes"
						/>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
	{#snippet footer()}
		<Button variant="primary" onclick={() => (versionsOpen = false)}>Done</Button>
	{/snippet}
</Drawer>

<Dialog
	bind:open={runAsOpen}
	title="Runs As"
	description="Runs started by a schedule, webhook, poll or event act as this service account. Runs started by hand act as whoever starts them."
>
	{#if canAssignRunAs}
		<form method="POST" action="?/runAs" id="run-as-form" use:enhance={notify}>
			<Field label="Service account" for="serviceAccountId">
				<Select
					id="serviceAccountId"
					name="serviceAccountId"
					value={workflow.runAs ?? ''}
					options={runAsOptions}
				/>
			</Field>
		</form>
	{:else}
		<p class="text-sm text-fg">{workflow.runAsName ?? 'No identity'}</p>
		<p class="mt-1 text-xs text-fg-muted">
			Changing it needs permission to publish workflows and manage service accounts.
		</p>
	{/if}
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (runAsOpen = false)}>
			{canAssignRunAs ? 'Cancel' : 'Close'}
		</Button>
		{#if canAssignRunAs}<Button type="submit" form="run-as-form" variant="primary">
				Save
			</Button>{/if}
	{/snippet}
</Dialog>

<Dialog
	bind:open={templateOpen}
	title="Save as Template"
	description="Offers this draft (and the form that starts it) as a template here and in every organization below."
>
	<form
		method="POST"
		action="?/saveTemplate"
		id="template-form"
		use:enhance={notify}
		class="flex flex-col gap-3"
	>
		<Field label="Template name" for="template-name">
			<Input id="template-name" name="name" required maxlength={200} value={workflow.name} />
		</Field>
		<Field label="Category" for="template-category" hint="Default: Your templates">
			<Input id="template-category" name="category" maxlength={100} />
		</Field>
		<Field label="Description" for="template-description">
			<Input
				id="template-description"
				name="description"
				maxlength={2000}
				value={workflow.description ?? ''}
			/>
		</Field>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (templateOpen = false)}>Cancel</Button>
		<Button type="submit" form="template-form" variant="primary">Save as Template</Button>
	{/snippet}
</Dialog>

<Dialog
	bind:open={detailsOpen}
	title="Name and Description"
	description={unsaved
		? 'Saved to the draft, along with your other unsaved changes. Publish to make them part of the version that runs.'
		: 'Saved to the draft. Publish to make them part of the version that runs.'}
>
	<form
		method="POST"
		action="?/details"
		id="details-form"
		class="flex flex-col gap-4"
		use:enhance={notify}
	>
		<input type="hidden" name="revision" value={workflow.revision} />
		{#if mode === 'visual'}
			<input type="hidden" name="document" value={JSON.stringify(visualDocument ?? {})} />
		{:else}
			<input type="hidden" name="yaml" value={yaml} />
		{/if}
		<Field label="Name" for="details-name">
			<Input id="details-name" name="name" required maxlength={200} value={workflow.name} />
		</Field>
		<Field label="Description" for="details-description" hint="Shown under About and in lists.">
			<textarea
				id="details-description"
				name="description"
				rows="3"
				maxlength="2000"
				class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg focus:border-accent focus:outline-none"
				>{workflow.description ?? ''}</textarea
			>
		</Field>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (detailsOpen = false)}>Cancel</Button>
		<Button type="submit" form="details-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

<Dialog bind:open={archiveOpen} title="Archive {workflow.name}?">
	<p class="text-sm text-fg-muted">
		It stops running: its schedules, polls and events no longer start runs, and its webhooks stop
		answering. Runs in progress finish. You can restore it later.
	</p>
	<form method="POST" action="?/archive" id="archive-form" use:enhance={notify}></form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (archiveOpen = false)}>Cancel</Button>
		<Button type="submit" form="archive-form" variant="danger">Archive</Button>
	{/snippet}
</Dialog>

<DeleteItemDialog
	bind:open={deleteOpen}
	noun="workflow"
	id={workflow.id}
	name={workflow.name}
	consequence="Its past runs stay in Runs."
/>

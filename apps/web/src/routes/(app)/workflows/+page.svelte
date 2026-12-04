<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import {
		Button,
		Dialog,
		Field,
		FilterMenu,
		Input,
		Select,
		type FilterOption
	} from '@usehuxley/ui';
	import {
		Bot,
		CircleDot,
		Clock,
		FileText,
		Play,
		Plus,
		RefreshCw,
		Webhook,
		Workflow,
		Zap
	} from '@lucide/svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.workflows)[number];

	let canWrite = $derived(data.user.grantedPermissions.includes('workflow:write'));

	/** How each kind of trigger is named and drawn. */
	const TRIGGERS: Record<string, { label: string; icon: typeof Clock }> = {
		schedule: { label: 'Schedule', icon: Clock },
		webhook: { label: 'Webhook', icon: Webhook },
		event: { label: 'Event', icon: Zap },
		poll: { label: 'Poll', icon: RefreshCw },
		form: { label: 'Form', icon: FileText },
		mcp_tool: { label: 'MCP tool', icon: Bot }
	};
	/** Triggers that start runs now: published, switched on, not manual. */
	const live = (w: Item) =>
		w.status === 'archived' || !w.currentVersion ? [] : w.triggers.filter((t) => t.enabled);

	// Filters of this page (tags and search are the list's own).
	let triggerFilter: string[] = $state([]);
	let statusFilter: string[] = $state([]);
	let triggerOptions: FilterOption[] = $derived([
		...Object.entries(TRIGGERS).map(([value, t]) => ({
			value,
			label: t.label,
			icon: t.icon,
			count: data.workflows.filter((w) => live(w).some((x) => x.type === value)).length
		})),
		{
			value: 'manual',
			label: 'Manual only',
			icon: Play,
			count: data.workflows.filter((w) => !live(w).length).length
		}
	]);
	const STATUS: [string, string, (w: Item) => boolean][] = [
		['published', 'Published', (w) => w.status === 'active' && !!w.currentVersion],
		[
			'changes',
			'Unpublished changes',
			(w) => w.status === 'active' && !!w.currentVersion && w.draftChanged
		],
		['never', 'Never published', (w) => w.status === 'active' && !w.currentVersion],
		['archived', 'Archived', (w) => w.status === 'archived']
	];
	let statusOptions: FilterOption[] = $derived(
		STATUS.map(([value, label, test]) => ({
			value,
			label,
			count: data.workflows.filter(test).length
		}))
	);
	function matches(w: Item): boolean {
		if (triggerFilter.length) {
			const kinds = live(w).map((t) => t.type);
			if (!triggerFilter.some((k) => (k === 'manual' ? !kinds.length : kinds.includes(k))))
				return false;
		}
		if (statusFilter.length && !STATUS.some(([v, , test]) => statusFilter.includes(v) && test(w)))
			return false;
		return true;
	}

	// New workflow.
	let creating = $state(false);
	$effect(() => {
		if (form && 'message' in form && form.message) creating = true;
	});
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
	let orgOptions = $derived(data.orgs.map((o) => ({ value: o.id, label: o.name })));
	let folderId = $derived(page.url.searchParams.get('folder') ?? '');
</script>

<svelte:head>
	<title>Workflows · Huxley</title>
</svelte:head>

<ItemList
	noun={{ one: 'workflow', many: 'workflows' }}
	items={data.workflows}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	{canWrite}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	href={(w: Item) => resolve('/(app)/workflows/[id]', { id: w.id })}
	searchText={(w: Item) =>
		`${w.key} ${live(w)
			.map((t) => `${TRIGGERS[t.type]?.label ?? t.type} ${t.detail}`)
			.join(' ')}`}
	filtering={triggerFilter.length > 0 || statusFilter.length > 0}
	{matches}
	onClearFilters={() => {
		triggerFilter = [];
		statusFilter = [];
	}}
	columns={[
		{ label: 'Version' },
		{
			label: 'Live triggers',
			title: 'Switched-on triggers of the published version, not counting Manual'
		},
		{ label: 'Last run' },
		{ label: 'Runs, 7 days', align: 'right' }
	]}
	muted={(w: Item) => w.status === 'archived'}
	emptyDescription="Workflows automate tasks: on a schedule, from a webhook or an event, or when someone starts them."
>
	{#snippet summary(scope: Item[])}
		{@const n = scope.length}
		{n}
		{n === 1 ? 'workflow' : 'workflows'}{folderId ? ' here and in subfolders' : ''} · {scope.filter(
			(w) => live(w).length
		).length} with live triggers ·
		<a href={resolve('/(app)/runs')} class="text-accent hover:underline">All runs</a>
	{/snippet}

	{#snippet actions()}
		{#if canWrite}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New workflow
			</Button>
		{/if}
	{/snippet}

	{#snippet filters()}
		<FilterMenu label="Trigger" icon={Zap} options={triggerOptions} bind:selected={triggerFilter} />
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
	{/snippet}

	{#snippet badges(w: Item)}
		{#if w.status === 'archived'}
			<span class="chip">Archived</span>
		{/if}
	{/snippet}

	{#snippet cells(w: Item)}
		{@const triggers = live(w)}
		<td class="px-2.5 whitespace-nowrap">
			<div class="flex items-center gap-1.5">
				{#if w.currentVersion}
					<span
						class="rounded bg-surface-sunken px-1.5 py-0.5 font-mono text-xs font-semibold text-fg"
					>
						v{w.currentVersion}
					</span>
					{#if w.draftChanged}
						<span class="chip warn" title="Unpublished changes saved as a draft">
							Draft v{w.currentVersion + 1}
						</span>
					{/if}
				{:else}
					<span class="chip warn" title="Never published">Draft v1</span>
				{/if}
			</div>
		</td>
		<td class="px-2.5 whitespace-nowrap">
			<div class="flex items-center gap-1">
				{#if w.status === 'archived'}
					<span class="text-[13px] text-fg-subtle">Archived</span>
				{:else if !w.currentVersion}
					<span class="text-[13px] text-fg-subtle">Not published yet</span>
				{:else if !triggers.length}
					<span class="text-[13px] text-fg-subtle">Manual only</span>
				{:else}
					{#each triggers.slice(0, 2) as t, i (i)}
						{@const kind = TRIGGERS[t.type]}
						<span class="trg" title="{kind?.label ?? t.type}{t.detail ? `: ${t.detail}` : ''}">
							{#if kind}<kind.icon size={13} class="text-accent" />{/if}
							<span class="truncate">{t.detail || kind?.label || t.type}</span>
						</span>
					{/each}
					{#if triggers.length > 2}
						<span
							class="trg font-mono font-semibold text-fg-subtle"
							title={triggers
								.slice(2)
								.map((t) => `${TRIGGERS[t.type]?.label ?? t.type}: ${t.detail}`)
								.join(', ')}
						>
							+{triggers.length - 2}
						</span>
					{/if}
				{/if}
			</div>
		</td>
		<td class="px-2.5 whitespace-nowrap">
			{#if !w.lastRun}
				<span class="text-[13px] text-fg-subtle">Never run</span>
			{:else if w.lastRun.status === 'queued' || w.lastRun.status === 'running'}
				<span class="inline-flex items-center gap-1.5 text-[13px] font-semibold text-accent">
					<span class="size-[7px] animate-pulse rounded-full bg-current"></span>
					Running · {ago(w.lastRun.at)}
				</span>
			{:else if w.lastRun.status === 'failed'}
				<span class="inline-flex items-center gap-1.5 text-[13px] font-semibold text-danger">
					<span class="size-[7px] rounded-full bg-current"></span>
					Failed · {ago(w.lastRun.at)}
				</span>
			{:else if w.lastRun.status === 'cancelled'}
				<span class="inline-flex items-center gap-1.5 text-[13px] text-fg-subtle">
					<span class="size-[7px] rounded-full bg-current"></span>
					Cancelled · {ago(w.lastRun.at)}
				</span>
			{:else}
				<span class="inline-flex items-center gap-1.5 text-[13px]">
					<span class="size-[7px] rounded-full bg-success"></span>
					{ago(w.lastRun.at)}
				</span>
			{/if}
		</td>
		<td class="px-2.5 text-right font-mono whitespace-nowrap text-fg-muted">
			{w.runs7d.toLocaleString()}
		</td>
	{/snippet}

	{#snippet emptyIcon()}<Workflow size={20} />{/snippet}
</ItemList>

<Dialog
	bind:open={creating}
	title="New workflow"
	description="Starts as a draft with one step to show the shape."
>
	<form method="POST" action="?/create" class="flex flex-col gap-4" use:enhance>
		<Field label="Name" for="name">
			<Input id="name" name="name" required maxlength={200} />
		</Field>
		<Field label="Key" for="key" hint="Optional; made from the name">
			<Input id="key" name="key" pattern="[a-z][a-z0-9\-]*" maxlength={64} />
		</Field>
		{#if data.orgs.length > 1}
			<Field label="Organization" for="orgId">
				<Select id="orgId" name="orgId" options={orgOptions} bind:value={orgId} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={orgId} />
		{/if}
		{#if form && 'message' in form && form.message}
			<p class="text-sm text-danger" role="alert">{form.message}</p>
		{/if}
		<div class="flex items-center justify-between gap-2">
			<a href={resolve('/(app)/workflows/templates')} class="text-sm text-accent hover:underline">
				Start from a template instead
			</a>
			<div class="flex gap-2">
				<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Create</Button>
			</div>
		</div>
	</form>
</Dialog>

<style>
	.chip {
		display: inline-flex;
		align-items: center;
		height: 20px;
		padding: 0 7px;
		border-radius: 10px;
		font-size: 11.5px;
		font-weight: 600;
		white-space: nowrap;
		background: var(--color-surface-sunken);
		color: var(--color-fg-muted);
	}
	.chip.warn {
		background: var(--color-warning-soft);
		color: var(--color-warning);
	}
	.trg {
		display: inline-flex;
		align-items: center;
		gap: 5px;
		height: 24px;
		max-width: 210px;
		padding: 0 8px;
		border: 1px solid var(--color-border);
		border-radius: 5px;
		background: var(--color-bg);
		font-size: 12px;
		font-weight: 500;
		color: var(--color-fg-muted);
		white-space: nowrap;
	}
</style>

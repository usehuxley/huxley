<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { ChartColumn, CircleDot, FolderKanban, Plus } from '@lucide/svelte';
	import { Button, Card, Dialog, Field, FilterMenu, Input, type FilterOption } from '@usehuxley/ui';
	import Chip from '#lib/lists/Chip.svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import OrgProjectFields from '#lib/lists/OrgProjectFields.svelte';
	import { openFromAddress } from '#lib/lists/newDialog.svelte.ts';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.dashboards)[number];

	const kind = (d: Item) => (d.builtinKey ? 'builtin' : d.ownerUserId ? 'personal' : 'shared');
	const KINDS = { builtin: 'Built-In', shared: 'Shared', personal: 'Personal' };
	let canManageProjects = $derived(data.user.grantedPermissions.includes('engine_project:manage'));

	let kindFilter: string[] = $state([]);
	let kindOptions: FilterOption[] = $derived(
		(Object.keys(KINDS) as (keyof typeof KINDS)[])
			.map((k) => ({
				value: k,
				label: KINDS[k],
				count: data.dashboards.filter((d) => kind(d) === k).length
			}))
			.filter((o) => o.count > 0 || kindFilter.includes(o.value))
	);

	// The Project filter: the projects dashboards are in, and none.
	const NO_PROJECT = 'none';
	let projectFilter: string[] = $state([]);
	let projectOptions: FilterOption[] = $derived([
		...data.projects
			.map((p) => ({
				value: p.id,
				label: p.name,
				count: data.dashboards.filter((d) => d.projectId === p.id).length
			}))
			.filter((o) => o.count > 0 || projectFilter.includes(o.value))
			.toSorted((a, b) => a.label.localeCompare(b.label)),
		{
			value: NO_PROJECT,
			label: 'No Project',
			count: data.dashboards.filter((d) => !d.projectId).length
		}
	]);
	const matches = (d: Item) =>
		(!kindFilter.length || kindFilter.includes(kind(d))) &&
		(!projectFilter.length || projectFilter.includes(d.projectId ?? NO_PROJECT));

	// Those you may change open in the designer; the rest (built-in ones,
	// shared ones you only see) open as people see them.
	const href = (d: Item) =>
		d.ownerUserId === data.user.id || (!d.ownerUserId && data.canManage)
			? resolve('/(app)/dashboards/[id]/edit', { id: d.id })
			: resolve('/(app)/dashboards/[id]', { id: d.id });

	// A project page's New Dashboard opens this: a shared dashboard in it.
	let creating = $state(false);
	openFromAddress(() => (creating = true));
	$effect(() => {
		if (form?.message) creating = true;
	});
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});
</script>

<PageTitle title="Dashboards" />

{#if data.waiting.length > 0}
	<div class="mb-4">
		<Card title="Waiting for Your Approval">
			<ul class="flex flex-col gap-2" aria-label="Waiting for your approval">
				{#each data.waiting as s (s.id)}
					<li class="flex flex-wrap items-center justify-between gap-2">
						<a
							href={resolve('/(app)/dashboards/submissions/[id]', { id: s.id })}
							class="font-medium text-accent hover:underline"
						>
							{s.snapshot.name}
						</a>
						<span class="text-sm text-fg-muted">
							{s.submittedByName ?? 'Someone'} · {new Date(s.submittedAt).toLocaleDateString()}
							{#if s.portal}· for the client portal too{/if}
						</span>
					</li>
				{/each}
			</ul>
		</Card>
	</div>
{/if}

<ItemList
	noun={{ one: 'dashboard', many: 'dashboards' }}
	items={data.dashboards}
	folders={data.folders}
	orgs={data.orgs}
	canWrite={data.canManage}
	tagging={data.tagging}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	projects={data.projects}
	{canManageProjects}
	{href}
	searchText={(d: Item) => `${d.key ?? ''} ${d.description ?? ''}`}
	filtering={kindFilter.length > 0 || projectFilter.length > 0}
	{matches}
	onClearFilters={() => {
		kindFilter = [];
		projectFilter = [];
	}}
	columns={[
		{ label: 'Key', sort: (i: Item) => i.key },
		{ label: 'Kind', sort: (i: Item) => KINDS[kind(i)] },
		{ label: 'Version', sort: (i: Item) => i.currentVersion },
		{ label: 'Updated', sort: (i: Item) => i.updatedAt }
	]}
	fixed={{
		is: (d: Item) => !!d.ownerUserId,
		why: 'Personal dashboards stay out of folders and projects and take no tags: share one first.'
	}}
	emptyDescription="Grids of widgets: numbers across tickets, time, assets and workflows."
>
	{#snippet summary(all: Item[])}
		{all.length}
		{all.length === 1 ? 'dashboard' : 'dashboards'} · grids of widgets, shown under Reports & Dashboards
	{/snippet}

	{#snippet actions()}
		<form method="POST" action="?/create" use:enhance>
			<Button type="submit" variant="primary"><Plus size={15} /> New Dashboard</Button>
		</form>
	{/snippet}

	{#snippet filters()}
		<FilterMenu label="Kind" icon={CircleDot} options={kindOptions} bind:selected={kindFilter} />
		{#if data.projects.length}
			<FilterMenu
				label="Project"
				icon={FolderKanban}
				options={projectOptions}
				bind:selected={projectFilter}
			/>
		{/if}
	{/snippet}

	{#snippet badges(d: Item)}
		{#if d.customized}
			<Chip title="This organization's own version of a built-in dashboard">
				Customized for {d.orgName ?? 'an organization'}
			</Chip>
		{/if}
		{#if d.portal}<Chip tone="info">In the Client Portal</Chip>{/if}
	{/snippet}

	{#snippet cells(d: Item)}
		<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">{d.key ?? d.id}</td>
		<td class="px-2.5 whitespace-nowrap"><Chip>{KINDS[kind(d)]}</Chip></td>
		<td class="px-2.5 whitespace-nowrap">
			<div class="flex items-center gap-1.5">
				<VersionCell currentVersion={d.currentVersion} draftChanged={d.draftChanged} />
				{#if d.builtinChanged}
					<Chip tone="warning" title="Differs from what Huxley ships">Changed</Chip>
				{/if}
				{#if d.builtinUpdate}
					<Chip tone="warning" title="Huxley ships a newer version of this built-in dashboard">
						Update available
					</Chip>
				{/if}
			</div>
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
			{d.updatedAt ? ago(d.updatedAt) : ''}
		</td>
	{/snippet}

	{#snippet emptyIcon()}<ChartColumn size={20} />{/snippet}
</ItemList>

<Dialog bind:open={creating} title="New Shared Dashboard">
	<form method="POST" action="?/createShared" use:enhance class="flex flex-col gap-4">
		<Field label="Name" for="dashboard-name">
			<Input id="dashboard-name" name="name" required />
		</Field>
		<OrgProjectFields orgs={data.orgs} projects={data.projects} {canManageProjects} bind:orgId />
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create</Button>
		</div>
	</form>
</Dialog>

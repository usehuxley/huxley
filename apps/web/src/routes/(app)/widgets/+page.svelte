<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Dialog, FilterMenu, type FilterOption } from '@usehuxley/ui';
	import { ChartColumn, CircleDot, Plus } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import OrgProjectFields from '#lib/lists/OrgProjectFields.svelte';
	import { openFromAddress } from '#lib/lists/newDialog.svelte.ts';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.widgets)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('dashboard:manage'));

	let statusFilter: string[] = $state([]);
	let statusOptions: FilterOption[] = $derived([
		{ value: 'active', label: 'Active', count: data.widgets.filter((s) => !s.archived).length },
		{ value: 'archived', label: 'Archived', count: data.widgets.filter((s) => s.archived).length }
	]);
	const matches = (b: Item) =>
		!statusFilter.length || statusFilter.includes(b.archived ? 'archived' : 'active');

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

<PageTitle title="Widgets" />

<ItemList
	noun={{ one: 'widget', many: 'widgets' }}
	items={data.widgets}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	canWrite={canManage}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	projects={data.projects}
	canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
	href={(b: Item) => resolve('/(app)/widgets/[id]', { id: b.id })}
	searchText={(b: Item) => `${b.key} ${b.description ?? ''}`}
	filtering={statusFilter.length > 0}
	{matches}
	onClearFilters={() => (statusFilter = [])}
	columns={[
		{ label: 'Key', sort: (i: Item) => i.key },
		{ label: 'Version', sort: (i: Item) => i.currentVersion },
		{ label: 'Updated', sort: (i: Item) => i.updatedAt }
	]}
	muted={(b: Item) => b.archived}
	archiving={{
		can: canManage,
		archived: (b: Item) => b.archived,
		consequence: 'Dashboards and pages that place it show it as unavailable.'
	}}
	deleting={{ can: canManage }}
	emptyDescription={canManage
		? 'A question and how to show its answer, for dashboards (and Home dashboards), client pages and the portal.'
		: 'None have been added yet.'}
>
	{#snippet summary(scope: Item[])}
		{scope.length}
		{scope.length === 1 ? 'widget' : 'widgets'} · placed on dashboards and pages by key
	{/snippet}

	{#snippet actions()}
		{#if canManage}
			<Button href={resolve('/(app)/settings/home')}>Home Dashboards</Button>
			{#if data.user.activeModules.includes('portal')}
				<Button href={resolve('/(app)/widget-layouts/[place]', { place: 'portal' })}>
					Portal Home Widgets
				</Button>
			{/if}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New Widget
			</Button>
		{/if}
	{/snippet}

	{#snippet filters()}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
	{/snippet}

	{#snippet badges(b: Item)}
		{#if b.archived}<Chip>Archived</Chip>{/if}
	{/snippet}

	{#snippet cells(b: Item)}
		<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">{b.key}</td>
		<td class="px-2.5 whitespace-nowrap">
			<VersionCell currentVersion={b.currentVersion} draftChanged={b.draftChanged} />
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">{ago(b.updatedAt)}</td>
	{/snippet}

	{#snippet emptyIcon()}<ChartColumn size={20} />{/snippet}
</ItemList>

<Dialog bind:open={creating} title="New Widget">
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<NameKeyFields />
		<OrgProjectFields
			orgs={data.orgs}
			projects={data.projects}
			canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
			bind:orgId
		/>
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create</Button>
		</div>
	</form>
</Dialog>

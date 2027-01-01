<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Dialog, Field, FilterMenu, Select, type FilterOption } from '@usehuxley/ui';
	import { CircleDot, FileChartColumn, FileText, Plus } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import OrgProjectFields from '#lib/lists/OrgProjectFields.svelte';
	import { openFromAddress } from '#lib/lists/newDialog.svelte.ts';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import { RECORDS, recordLabel } from '#lib/reports/blocks.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.reports)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('report:manage'));

	let kindFilter: string[] = $state([]);
	let statusFilter: string[] = $state([]);
	let kindOptions: FilterOption[] = $derived(
		[
			{ value: '', label: 'Data report' },
			...RECORDS.map((r) => ({ value: r.value, label: r.label }))
		]
			.map((o) => ({
				...o,
				count: data.reports.filter((r) => (r.record ?? '') === o.value).length
			}))
			.filter((o) => o.count > 0 || kindFilter.includes(o.value))
	);
	let statusOptions: FilterOption[] = $derived([
		{ value: 'active', label: 'Active', count: data.reports.filter((s) => !s.archived).length },
		{ value: 'archived', label: 'Archived', count: data.reports.filter((s) => s.archived).length }
	]);
	const matches = (r: Item) =>
		(!kindFilter.length || kindFilter.includes(r.record ?? '')) &&
		(!statusFilter.length || statusFilter.includes(r.archived ? 'archived' : 'active'));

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

<PageTitle title="Reports" />

<ItemList
	noun={{ one: 'report', many: 'reports' }}
	items={data.reports}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	canWrite={canManage}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	projects={data.projects}
	canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
	href={(r: Item) => resolve('/(app)/reports/[id]', { id: r.id })}
	searchText={(r: Item) => `${r.key} ${r.description ?? ''} ${recordLabel(r.record)}`}
	filtering={kindFilter.length > 0 || statusFilter.length > 0}
	{matches}
	onClearFilters={() => {
		kindFilter = [];
		statusFilter = [];
	}}
	columns={[
		{ label: 'Key', sort: (i: Item) => i.key },
		{ label: 'For', sort: (i: Item) => recordLabel(i.record) },
		{ label: 'Version', sort: (i: Item) => i.currentVersion },
		{ label: 'Updated', sort: (i: Item) => i.updatedAt }
	]}
	muted={(r: Item) => r.archived}
	archiving={{
		can: canManage,
		archived: (r: Item) => r.archived,
		consequence: 'It can no longer be rendered.'
	}}
	deleting={{ can: canManage }}
	emptyDescription={canManage
		? 'PDFs designed here: a monthly report from your data, or how invoices and quotes look.'
		: 'None have been added yet.'}
>
	{#snippet summary(scope: Item[])}
		{scope.length}
		{scope.length === 1 ? 'report' : 'reports'} · PDFs from your data and records
	{/snippet}

	{#snippet actions()}
		{#if canManage}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New Report
			</Button>
		{/if}
	{/snippet}

	{#snippet filters()}
		<FilterMenu label="For" icon={FileText} options={kindOptions} bind:selected={kindFilter} />
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
	{/snippet}

	{#snippet badges(r: Item)}
		{#if r.archived}<Chip>Archived</Chip>{/if}
	{/snippet}

	{#snippet cells(r: Item)}
		<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">{r.key}</td>
		<td class="px-2.5 whitespace-nowrap"><Chip>{recordLabel(r.record)}</Chip></td>
		<td class="px-2.5 whitespace-nowrap">
			<VersionCell currentVersion={r.currentVersion} draftChanged={r.draftChanged} />
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">{ago(r.updatedAt)}</td>
	{/snippet}

	{#snippet emptyIcon()}<FileChartColumn size={20} />{/snippet}
</ItemList>

<Dialog bind:open={creating} title="New Report">
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<NameKeyFields />
		<Field
			label="Start From"
			for="from"
			hint="A built-in record PDF to change, or a blank data report."
		>
			<Select
				id="from"
				name="from"
				value=""
				options={[
					{ value: '', label: 'A blank report' },
					...data.builtins.map((b) => ({ value: b.record, label: `The built-in ${b.name}` }))
				]}
			/>
		</Field>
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

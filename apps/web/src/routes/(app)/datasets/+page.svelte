<script lang="ts">
	import NameKeyFields from '#lib/library/NameKeyFields.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import {
		Button,
		Dialog,
		Field,
		FilterMenu,
		Input,
		Select,
		type FilterOption
	} from '@usehuxley/ui';
	import { Building2, Clock, Database, Package, Plus } from '@lucide/svelte';
	import ItemList from '#lib/lists/ItemList.svelte';
	import OrgProjectFields from '#lib/lists/OrgProjectFields.svelte';
	import { openFromAddress } from '#lib/lists/newDialog.svelte.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	type Item = (typeof data.datasets)[number];
	let canManage = $derived(data.user.grantedPermissions.includes('dataset:manage'));
	let canQuery = $derived(data.user.grantedPermissions.includes('platform:datasets:sql'));
	const types = ['text', 'integer', 'number', 'boolean', 'timestamp', 'date', 'json', 'uuid'].map(
		(t) => ({ value: t, label: t })
	);
	let columns = $state([{ name: '', type: 'text', key: true }]);

	let creating = $state(false);
	openFromAddress(() => (creating = true));
	$effect(() => {
		if (form?.message) creating = true;
	});
	let orgId = $state('');
	$effect(() => {
		if (!orgId) orgId = data.orgs[0]?.id ?? '';
	});

	// Filters of this page (tags and search are the list's own).
	let orgFilter: string[] = $state([]);
	let sourceFilter: string[] = $state([]);
	let updatedFilter: string[] = $state([]);
	const count = (test: (d: Item) => boolean) => data.datasets.filter(test).length;
	let orgFilterOptions: FilterOption[] = $derived(
		data.orgs
			.map((o) => ({ value: o.id, label: o.name, count: count((d) => d.orgId === o.id) }))
			.filter((o) => o.count > 0)
	);
	const SOURCE: [string, string, (d: Item) => boolean][] = [
		['custom', 'Made here', (d) => !d.system],
		['builtin', 'Built-in', (d) => d.system]
	];
	const DAY = 86_400_000;
	const age = (d: Item) => Date.now() - new Date(d.updatedAt).getTime();
	const UPDATED: [string, string, (d: Item) => boolean][] = [
		['24h', 'Last 24 hours', (d) => age(d) < DAY],
		['7d', 'Last 7 days', (d) => age(d) < 7 * DAY],
		['30d', 'Last 30 days', (d) => age(d) < 30 * DAY],
		['older', 'Over 30 days ago', (d) => age(d) >= 30 * DAY]
	];
	const options = (list: [string, string, (d: Item) => boolean][]): FilterOption[] =>
		list.map(([value, label, test]) => ({ value, label, count: count(test) }));
	const passes = (list: [string, string, (d: Item) => boolean][], chosen: string[], d: Item) =>
		!chosen.length || list.some(([v, , test]) => chosen.includes(v) && test(d));
	function matches(d: Item): boolean {
		if (orgFilter.length && !orgFilter.includes(d.orgId)) return false;
		return passes(SOURCE, sourceFilter, d) && passes(UPDATED, updatedFilter, d);
	}
</script>

<svelte:head>
	<title>Datasets · Huxley</title>
</svelte:head>

<ItemList
	noun={{ one: 'dataset', many: 'datasets' }}
	items={data.datasets}
	folders={data.folders}
	orgs={data.orgs}
	tagging={data.tagging}
	canWrite={canManage}
	canManageTags={data.user.grantedPermissions.includes('tag:manage')}
	projects={data.projects}
	canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
	href={(d: Item) => resolve('/(app)/datasets/[id]', { id: d.id })}
	searchText={(d: Item) =>
		`${d.key} ${d.description ?? ''} ${d.columns.map((c) => c.name).join(' ')}`}
	columns={[{ label: 'Key' }, { label: 'Columns' }, { label: 'Updated' }]}
	{matches}
	filtering={orgFilter.length + sourceFilter.length + updatedFilter.length > 0}
	onClearFilters={() => {
		orgFilter = [];
		sourceFilter = [];
		updatedFilter = [];
	}}
	emptyDescription="Typed tables of data kept in Huxley, synced from integrations or written by workflows, for workflows and forms to use."
>
	{#snippet summary(scope: Item[])}
		{scope.length}
		{scope.length === 1 ? 'dataset' : 'datasets'} · each organization sees only its own rows
		{#if canQuery}
			·
			<a href={resolve('/(app)/datasets/sql')} class="text-accent hover:underline">
				SQL Console
			</a>{/if}
	{/snippet}

	{#snippet filters()}
		{#if orgFilterOptions.length > 1}
			<FilterMenu
				label="Organization"
				icon={Building2}
				options={orgFilterOptions}
				bind:selected={orgFilter}
			/>
		{/if}
		<FilterMenu
			label="Source"
			icon={Package}
			options={options(SOURCE)}
			bind:selected={sourceFilter}
		/>
		<FilterMenu
			label="Updated"
			icon={Clock}
			options={options(UPDATED)}
			bind:selected={updatedFilter}
		/>
	{/snippet}

	{#snippet actions()}
		{#if canManage}
			<Button variant="primary" onclick={() => (creating = true)}>
				<Plus size={15} /> New Dataset
			</Button>
		{/if}
	{/snippet}

	{#snippet cells(d: Item)}
		<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">{d.key}</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap">
			{d.columns.length}
			{d.columns.length === 1 ? 'column' : 'columns'}
			{#if d.primaryKey.length}
				<span class="text-fg-subtle">
					· key <span class="font-mono text-xs">{d.primaryKey.join(', ')}</span>
				</span>
			{/if}
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">{ago(d.updatedAt)}</td>
	{/snippet}

	{#snippet emptyIcon()}<Database size={20} />{/snippet}
</ItemList>

<Dialog bind:open={creating} title="New dataset">
	<form method="POST" action="?/create" use:enhance class="flex flex-col gap-4">
		<NameKeyFields />
		<OrgProjectFields
			orgs={data.orgs}
			projects={data.projects}
			canManageProjects={data.user.grantedPermissions.includes('engine_project:manage')}
			bind:orgId
		/>
		<fieldset class="flex flex-col gap-2">
			<legend class="text-sm font-medium text-fg">Columns</legend>
			<p class="text-xs text-fg-muted">
				Lowercase letters, digits and underscores. Key columns identify a row within an
				organization: writing a row with the same key updates it.
			</p>
			{#each columns as column, i (i)}
				<div class="flex flex-wrap items-end gap-3">
					<Field label="Column {i + 1}" for="column-{i}">
						<Input
							id="column-{i}"
							name="columnName"
							bind:value={column.name}
							pattern="[a-z][a-z0-9_]*"
							maxlength={63}
						/>
					</Field>
					<Field label="Type" for="type-{i}">
						<Select id="type-{i}" name="columnType" options={types} bind:value={column.type} />
					</Field>
					<label class="flex items-center gap-1.5 pb-2 text-sm">
						<input type="checkbox" name="columnKey" value={i} bind:checked={column.key} /> Key
					</label>
					{#if columns.length > 1}
						<Button type="button" variant="ghost" size="sm" onclick={() => columns.splice(i, 1)}>
							Remove
						</Button>
					{/if}
				</div>
			{/each}
			<div>
				<Button
					type="button"
					variant="secondary"
					size="sm"
					onclick={() => columns.push({ name: '', type: 'text', key: false })}
				>
					Add Column
				</Button>
			</div>
		</fieldset>
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Create</Button>
		</div>
	</form>
</Dialog>

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Button, FilterMenu, type FilterOption } from '@usehuxley/ui';
	import { ChartColumn, Download, FileChartColumn, Layers, Pencil } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import SimpleList from '#lib/lists/SimpleList.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Entry = (typeof data.entries)[number];

	const KINDS: Record<Entry['group'], string> = {
		builtin: 'Built-In Dashboard',
		shared: 'Shared Dashboard',
		personal: 'Personal Dashboard',
		report: 'Report'
	};
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));
	let manyOrgs = $derived(new Set(data.entries.map((e) => e.orgId).filter(Boolean)).size > 1);

	let kindFilter: string[] = $state([]);
	let kindOptions: FilterOption[] = $derived(
		(Object.keys(KINDS) as Entry['group'][])
			.map((g) => ({
				value: g,
				label: KINDS[g],
				count: data.entries.filter((e) => e.group === g).length
			}))
			.filter((o) => o.count > 0 || kindFilter.includes(o.value))
	);

	const href = (e: Entry) =>
		e.kind === 'dashboard'
			? resolve('/(app)/dashboards/[id]', { id: e.id })
			: resolve('/(app)/reports/[id]/pdf', { id: e.id });
	let dashboards = $derived(data.entries.filter((e) => e.kind === 'dashboard').length);
	let reports = $derived(data.entries.length - dashboards);
</script>

<PageTitle title="Reports & Dashboards" />

<SimpleList
	title="Reports & Dashboards"
	noun="reports and dashboards"
	items={data.entries}
	{href}
	download={(e: Entry) => e.kind === 'report'}
	searchText={(e: Entry) =>
		`${e.description ?? ''} ${KINDS[e.group]} ${e.orgId ? (orgName.get(e.orgId) ?? '') : ''}`}
	filtering={kindFilter.length > 0}
	matches={(e: Entry) => !kindFilter.length || kindFilter.includes(e.group)}
	onClearFilters={() => (kindFilter = [])}
	columns={[
		{ label: 'Kind', sort: (i: Entry) => KINDS[i.group] },
		{ label: 'Description', sort: (i: Entry) => i.description },
		...(manyOrgs
			? [{ label: 'Organization', sort: (i: Entry) => i.orgId && orgName.get(i.orgId) }]
			: []),
		{ label: 'Updated', sort: (i: Entry) => i.updatedAt }
	]}
	emptyDescription="Dashboards and reports you can see show here. They’re designed in Engine."
>
	{#snippet summary()}
		{dashboards}
		{dashboards === 1 ? 'dashboard' : 'dashboards'} and {reports}
		{reports === 1 ? 'report' : 'reports'} you can open
	{/snippet}

	{#snippet actions()}
		{#if data.canDesign}
			<Button href={resolve('/(app)/engine/dashboards')}>
				<Pencil size={15} /> Design Dashboards
			</Button>
		{/if}
		{#if data.canDesignReports}
			<Button href={resolve('/(app)/reports')}>
				<Layers size={15} /> Design Reports
			</Button>
		{/if}
	{/snippet}

	{#snippet filters()}
		<FilterMenu label="Kind" icon={ChartColumn} options={kindOptions} bind:selected={kindFilter} />
	{/snippet}

	{#snippet icon(e: Entry)}
		{#if e.kind === 'dashboard'}
			<ChartColumn size={16} class="shrink-0 text-fg-subtle" aria-hidden="true" />
		{:else}
			<FileChartColumn size={16} class="shrink-0 text-fg-subtle" aria-hidden="true" />
		{/if}
	{/snippet}

	{#snippet cells(e: Entry)}
		<td class="px-2.5 whitespace-nowrap">
			<Chip tone={e.kind === 'report' ? 'info' : 'neutral'}>{KINDS[e.group]}</Chip>
		</td>
		<td class="max-w-[28rem] truncate px-2.5 text-[13px] text-fg-muted" title={e.description}>
			{e.description ?? ''}
		</td>
		{#if manyOrgs}
			<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
				{e.orgId ? (orgName.get(e.orgId) ?? '') : ''}
			</td>
		{/if}
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
			{e.updatedAt ? ago(e.updatedAt) : ''}
		</td>
	{/snippet}

	{#snippet rowActions(e: Entry)}
		{#if e.kind === 'report'}
			<a
				href={href(e)}
				class="inline-grid size-8 place-items-center rounded-control text-fg-subtle hover:bg-surface-raised hover:text-fg"
				aria-label="Download {e.name} as PDF"
				title="Download PDF"
				data-sveltekit-reload
				download
			>
				<Download size={15} />
			</a>
		{/if}
	{/snippet}

	{#snippet emptyIcon()}<ChartColumn size={20} />{/snippet}
</SimpleList>

<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ChartColumn, CircleDot, Plus } from '@lucide/svelte';
	import { Button, Card, FilterMenu, type FilterOption } from '@usehuxley/ui';
	import Chip from '#lib/lists/Chip.svelte';
	import SimpleList from '#lib/lists/SimpleList.svelte';
	import VersionCell from '#lib/lists/VersionCell.svelte';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	type Item = (typeof data.dashboards)[number];

	const kind = (d: Item) => (d.builtin ? 'builtin' : d.ownerUserId ? 'personal' : 'shared');
	const KINDS = { builtin: 'Built-In', shared: 'Shared', personal: 'Personal' };
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));
	let manyOrgs = $derived(new Set(data.dashboards.map((d) => d.orgId).filter(Boolean)).size > 1);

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

	// Those you may change open in the designer; the rest (built-in ones,
	// shared ones you only see) open as people see them.
	const href = (d: Item) =>
		d.ownerUserId === data.user.id || (!d.ownerUserId && data.canManage)
			? resolve('/(app)/dashboards/[id]/edit', { id: d.id })
			: resolve('/(app)/dashboards/[id]', { id: d.id });
</script>

<svelte:head><title>Dashboards · Huxley</title></svelte:head>

<SimpleList
	title="Dashboards"
	noun="dashboards"
	items={data.dashboards}
	{href}
	searchText={(d: Item) =>
		`${d.key ?? ''} ${d.description ?? ''} ${d.orgId ? (orgName.get(d.orgId) ?? '') : ''}`}
	filtering={kindFilter.length > 0}
	matches={(d: Item) => !kindFilter.length || kindFilter.includes(kind(d))}
	onClearFilters={() => (kindFilter = [])}
	nameLabel="Dashboard"
	columns={[
		{ label: 'Key' },
		{ label: 'Kind' },
		...(manyOrgs ? [{ label: 'Organization' }] : []),
		{ label: 'Version' },
		{ label: 'Updated' }
	]}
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

	{#snippet above()}
		{#if data.waiting.length > 0}
			<div class="mb-4">
				<Card title="Waiting for your approval">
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
	{/snippet}

	{#snippet filters()}
		<FilterMenu label="Kind" icon={CircleDot} options={kindOptions} bind:selected={kindFilter} />
	{/snippet}

	{#snippet icon()}
		<ChartColumn size={16} class="shrink-0 text-fg-subtle" aria-hidden="true" />
	{/snippet}

	{#snippet badges(d: Item)}
		{#if d.portal}<Chip tone="info">In the Client Portal</Chip>{/if}
	{/snippet}

	{#snippet cells(d: Item)}
		<td class="px-2.5 font-mono text-xs whitespace-nowrap text-fg-muted">{d.key ?? d.id}</td>
		<td class="px-2.5 whitespace-nowrap"><Chip>{KINDS[kind(d)]}</Chip></td>
		{#if manyOrgs}
			<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
				{d.orgId ? (orgName.get(d.orgId) ?? '') : ''}
			</td>
		{/if}
		<td class="px-2.5 whitespace-nowrap">
			<div class="flex items-center gap-1.5">
				<VersionCell currentVersion={d.currentVersion} draftChanged={d.draftChanged} />
				{#if d.builtinChanged}
					<Chip tone="warning" title="Differs from what Huxley ships">Changed</Chip>
				{/if}
			</div>
		</td>
		<td class="px-2.5 text-[13px] whitespace-nowrap text-fg-muted">
			{d.updatedAt ? ago(d.updatedAt) : ''}
		</td>
	{/snippet}

	{#snippet emptyIcon()}<ChartColumn size={20} />{/snippet}
</SimpleList>

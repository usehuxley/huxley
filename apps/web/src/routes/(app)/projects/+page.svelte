<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { resolve } from '$app/paths';
	import { Activity, Building2, CircleDot, Plus } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { HEALTH, STATUSES, label } from '#lib/projects/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let packMessage = $derived(form && 'packMessage' in form ? (form.packMessage ?? null) : null);
	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	const HEALTH_OPTIONS = Object.entries(HEALTH).map(([value, [label]]) => ({ value, label }));
	let filtering = $derived(Boolean(data.q || data.orgId || data.status || data.health));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, org: undefined, status: undefined, health: undefined });
	}
</script>

<PageTitle title="Projects" />

<div class="flex flex-col gap-6">
	{#if packMessage || data.setup.packs.some((p) => !p.active)}
		<div class="flex flex-col gap-2">
			<ModulePacksBanner
				module="projects"
				packs={data.setup.packs}
				canInstall={data.setup.canInstall}
				message={packMessage}
			/>
		</div>
	{/if}
	<div class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Projects</h1>
			<p class="mt-1 text-fg-muted">Client projects: their tasks, milestones and budget.</p>
		</div>
		<div class="flex gap-2">
			{#if data.canManage}
				<Button href={resolve('/(app)/projects/templates')}>Project Templates</Button>
				<Button href={resolve('/(app)/projects/new')} variant="primary">
					<Plus size={16} /> New Project
				</Button>
			{/if}
		</div>
	</div>
	<div class="-mb-3.5 flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search projects"
			placeholder="Project or client"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		{#if data.clients.length > 1}
			<FilterMenu
				label="Client"
				icon={Building2}
				single
				options={data.clients}
				selected={data.orgId ? [data.orgId] : []}
				onchange={(s: string[]) => refilter({ org: s[0] })}
			/>
		{/if}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={[...STATUSES]}
			selected={data.status ? [data.status] : []}
			onchange={(s: string[]) => refilter({ status: s[0] })}
		/>
		<FilterMenu
			label="Health"
			icon={Activity}
			single
			options={HEALTH_OPTIONS}
			selected={data.health ? [data.health] : []}
			onchange={(s: string[]) => refilter({ health: s[0] })}
		/>
		{#if filtering}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
	</div>

	{#if data.projects.length === 0}
		<EmptyState
			title={filtering ? 'No projects match' : 'No projects yet'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'Start one from a template, or from scratch.'}
		/>
	{:else}
		<Card>
			<ul class="flex flex-col divide-y divide-border" aria-label="Projects">
				{#each data.projects as p (p.id)}
					<li class="flex flex-wrap items-center justify-between gap-3 py-3">
						<div class="min-w-0">
							<a
								href={resolve('/(app)/projects/[id]', { id: p.id })}
								class="font-medium text-accent hover:underline"
							>
								{p.name}
							</a>
							<p class="text-sm text-fg-muted">
								{p.orgName} · {label(STATUSES, p.status)} · from {p.startOn}
							</p>
						</div>
						<div class="flex flex-wrap items-center gap-2 text-sm">
							<span class="text-fg-muted">{p.progress.done}/{p.progress.total} tasks</span>
							{#if p.burnPercent !== null && p.burnPercent !== undefined}
								<span class="text-fg-muted tabular-nums">{p.burnPercent}% of budget</span>
							{/if}
							<Badge tone={HEALTH[p.health.level]?.[1] ?? 'neutral'}>
								{HEALTH[p.health.level]?.[0] ?? p.health.level}
							</Badge>
						</div>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

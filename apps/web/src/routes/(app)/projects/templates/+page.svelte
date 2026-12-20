<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Building2, LayoutTemplate, Plus } from '@lucide/svelte';
	import { Button, Card, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const count = (t: (typeof data.templates)[number]) =>
		(t.structure.phases ?? []).reduce((n, p) => n + (p.tasks ?? []).length, 0);

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.orgId));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, org: undefined });
	}
</script>

<PageTitle title="Project Templates" />

<div class="flex flex-col gap-6">
	<div class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Project Templates</h1>
			<p class="mt-1 text-sm text-fg-muted">
				Phases, tasks with estimates, and milestones that new projects start from.
			</p>
		</div>
		<Button href={resolve('/(app)/projects/templates/[id]', { id: 'new' })} variant="primary">
			<Plus size={16} /> New Template
		</Button>
	</div>

	<div class="-mb-3.5 flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search templates"
			placeholder="Name or description"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		{#if data.providers.length > 1}
			<FilterMenu
				label="Organization"
				icon={Building2}
				single
				options={data.providers}
				selected={data.orgId ? [data.orgId] : []}
				onchange={(s: string[]) => refilter({ org: s[0] })}
			/>
		{/if}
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

	{#if data.templates.length === 0}
		<EmptyState
			title={filtering ? 'No templates match' : 'No templates yet'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'Set out the phases, tasks and milestones a kind of project goes through.'}
		>
			{#snippet icon()}<LayoutTemplate size={20} />{/snippet}
		</EmptyState>
	{:else}
		<Card>
			<ul class="flex flex-col divide-y divide-border" aria-label="Templates">
				{#each data.templates as t (t.id)}
					<li class="flex items-center justify-between gap-2 py-2 text-sm first:pt-0 last:pb-0">
						<a
							href={resolve('/(app)/projects/templates/[id]', { id: t.id })}
							class="text-accent hover:underline"
						>
							{t.name}
						</a>
						<span class="text-fg-muted">
							{(t.structure.phases ?? []).length} phases · {count(t)} tasks · {(
								t.structure.milestones ?? []
							).length} milestones
						</span>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

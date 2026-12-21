<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { UserRound } from '@lucide/svelte';
	import { Badge, Card, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { scoreTone } from '#lib/advisory/labels.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.mine));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, mine: undefined });
	}
</script>

<PageTitle title="Advised Clients" />

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Advised Clients</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			Each client's tier, advisors, and how well it lines up with your standards.
		</p>
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search clients"
			placeholder="Search by name"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Advisor"
			icon={UserRound}
			single
			options={[{ value: 'on', label: 'Me' }]}
			selected={data.mine ? ['on'] : []}
			onchange={(selected: string[]) => refilter({ mine: selected[0] })}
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

	<Card>
		{#if data.clients.length === 0}
			<EmptyState
				title={filtering ? 'No clients match' : 'No clients'}
				description={data.q
					? 'Try another search, or clear the filters.'
					: data.mine
						? "You're not the vCIO, vCISO or account manager for any client yet."
						: 'No active client companies here.'}
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Clients">
				{#each data.clients as c (c.orgId)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/advisory/clients/[id]', { id: c.orgId })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{c.name}
							</a>
							<p class="text-xs text-fg-subtle">
								{c.tierName ?? 'No tier'}{#if c.vcioNames.length > 0}
									· vCIO {c.vcioNames.join(', ')}{/if}{#if c.vcisoNames.length > 0}
									· vCISO {c.vcisoNames.join(', ')}{/if}
							</p>
						</div>
						{#if c.openReviews}<Badge tone="info">Review open</Badge>{/if}
						{#if c.misaligned}<Badge tone="danger">{c.misaligned} misaligned</Badge>{/if}
						{#if c.due}<Badge tone="warning">{c.due} due</Badge>{/if}
						<Badge tone={scoreTone(c.alignment)}>
							{c.alignment == null ? 'Not scored' : `${Math.round(c.alignment)}% aligned`}
						</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

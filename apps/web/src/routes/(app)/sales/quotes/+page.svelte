<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot, Plus } from '@lucide/svelte';
	import { Badge, Button, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { QUOTE_STATUSES, label, money, quoteRef, quoteTone } from '#lib/sales/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.status || data.orgId));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, status: undefined, org: undefined });
	}
	// Margins come only to those who may see costs (cost:read).
	let showMargins = $derived(data.quotes.some((q) => q.totals.firstYearCost !== undefined));
</script>

<PageTitle title="Quotes · Sales" />

<div class="flex flex-col gap-5">
	<ModulePacksBanner
		module="sales"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Quotes</h1>
			<p class="mt-1 text-sm text-fg-subtle">What's been offered, and what clients said.</p>
		</div>
		{#if data.canWrite}
			<div class="ml-auto">
				<Button href={resolve('/(app)/sales/quotes/new')} variant="primary">
					<Plus size={16} /> New Quote
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search quotes"
			placeholder="Title, client or number"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={[...QUOTE_STATUSES]}
			selected={data.status ? [data.status] : []}
			onchange={(s: string[]) => refilter({ status: s[0] })}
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

	{#if data.quotes.length === 0}
		<EmptyState
			title={filtering ? 'No quotes match' : 'No quotes'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'Quotes you draft for clients show here.'}
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Quotes">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Quote</th>
						<th scope="col" class="px-4 py-2.5">Client</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5 text-right">One-time</th>
						<th scope="col" class="px-4 py-2.5 text-right">Monthly</th>
						{#if showMargins}<th scope="col" class="px-4 py-2.5 text-right">Margin</th>{/if}
						<th scope="col" class="px-4 py-2.5 text-right">Updated</th>
					</tr>
				</thead>
				<tbody>
					{#each data.quotes as q (q.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/sales/quotes/[id]', { id: q.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{q.title}
								</a>
								<span class="block font-mono text-xs text-fg-subtle">
									{quoteRef(q.number)} · rev {q.revision}
								</span>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{q.orgName}</td>
							<td class="px-4 py-2.5">
								<Badge tone={quoteTone(q.status)}>{label(QUOTE_STATUSES, q.status)}</Badge>
							</td>
							<td class="px-4 py-2.5 text-right font-mono tabular-nums">
								{money(q.totals.oneTime, q.currency)}
							</td>
							<td class="px-4 py-2.5 text-right font-mono tabular-nums">
								{money(q.totals.monthly, q.currency)}
							</td>
							{#if showMargins}
								<td class="px-4 py-2.5 text-right font-mono tabular-nums">
									{q.totals.marginPct != null ? `${q.totals.marginPct}%` : ''}
								</td>
							{/if}
							<td class="px-4 py-2.5 text-right whitespace-nowrap text-fg-muted">
								{new Date(q.updatedAt).toLocaleDateString()}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

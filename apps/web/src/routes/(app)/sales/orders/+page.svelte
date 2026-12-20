<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot } from '@lucide/svelte';
	import { Badge, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { ORDER_STATUSES, label, money, orderTone } from '#lib/sales/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.status || data.orgId));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, status: undefined, org: undefined });
	}
</script>

<PageTitle title="Orders · Sales" />

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Orders</h1>
		<p class="mt-1 text-sm text-fg-subtle">Accepted quotes, being delivered and handed off.</p>
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search orders"
			placeholder="Title, client or SO number"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={[...ORDER_STATUSES]}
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

	{#if data.orders.length === 0}
		<EmptyState
			title={filtering ? 'No orders match' : 'No orders'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'When a client accepts a quote, its order shows here to deliver.'}
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Sales orders">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Order</th>
						<th scope="col" class="px-4 py-2.5">Client</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5 text-right">One-time</th>
						<th scope="col" class="px-4 py-2.5 text-right">Monthly</th>
						<th scope="col" class="px-4 py-2.5 text-right">Ordered</th>
					</tr>
				</thead>
				<tbody>
					{#each data.orders as o (o.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/sales/orders/[id]', { id: o.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{o.title}
								</a>
								<span class="block font-mono text-xs text-fg-subtle">SO-{o.number}</span>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{o.orgName}</td>
							<td class="px-4 py-2.5">
								<Badge tone={orderTone(o.status)}>{label(ORDER_STATUSES, o.status)}</Badge>
							</td>
							<td class="px-4 py-2.5 text-right font-mono tabular-nums">
								{money(o.oneTime, o.currency)}
							</td>
							<td class="px-4 py-2.5 text-right font-mono tabular-nums">
								{money(o.monthly, o.currency)}
							</td>
							<td class="px-4 py-2.5 text-right whitespace-nowrap text-fg-muted">
								{new Date(o.createdAt).toLocaleDateString()}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

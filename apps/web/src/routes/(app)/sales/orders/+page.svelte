<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot } from '@lucide/svelte';
	import { Badge, EmptyState, FilterMenu, SearchBox, Table, Th, TableView } from '@usehuxley/ui';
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

	const view = new TableView(() => data.orders, {
		order: (o) => o.title,
		client: (o) => o.orgName,
		status: (o) => label(ORDER_STATUSES, o.status),
		oneTime: (o) => Number(o.oneTime),
		monthly: (o) => Number(o.monthly),
		ordered: (o) => o.createdAt
	});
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
		<Table {view} noun="orders" aria-label="Sales orders">
			<thead>
				<tr>
					<Th sort="order">Order</Th>
					<Th sort="client">Client</Th>
					<Th sort="status">Status</Th>
					<Th sort="oneTime" align="right">One-time</Th>
					<Th sort="monthly" align="right">Monthly</Th>
					<Th sort="ordered" align="right">Ordered</Th>
				</tr>
			</thead>
			<tbody>
				{#each view.shown as o (o.id)}
					<tr>
						<td>
							<a data-row-link href={resolve('/(app)/sales/orders/[id]', { id: o.id })}>
								{o.title}
							</a>
							<span class="block font-mono text-xs text-fg-subtle">SO-{o.number}</span>
						</td>
						<td class="text-fg-muted">{o.orgName}</td>
						<td>
							<Badge tone={orderTone(o.status)}>{label(ORDER_STATUSES, o.status)}</Badge>
						</td>
						<td class="text-right font-mono tabular-nums">
							{money(o.oneTime, o.currency)}
						</td>
						<td class="text-right font-mono tabular-nums">
							{money(o.monthly, o.currency)}
						</td>
						<td class="text-right whitespace-nowrap text-fg-muted">
							{new Date(o.createdAt).toLocaleDateString()}
						</td>
					</tr>
				{/each}
			</tbody>
		</Table>
	{/if}
</div>

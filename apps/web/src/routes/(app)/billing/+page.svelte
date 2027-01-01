<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Building2, CalendarRange, Receipt } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		DateRangeFilter,
		EmptyState,
		FilterMenu,
		SearchBox,
		toast,
		Table,
		Th,
		TableView
	} from '@usehuxley/ui';
	import { billingPeriods, lastMonth, money } from '#lib/billing/labels.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let picked = $state<string[]>([]);
	let total = $derived(data.unbilled.reduce((t, u) => t + Number(u.total), 0));
	let currency = $derived(data.unbilled[0]?.currency ?? 'USD');

	// Search and filters are in the address: the server finds the clients.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	const PERIODS = billingPeriods();
	const usual = lastMonth();
	let filtering = $derived(Boolean(data.q));
	let changed = $derived(Boolean(data.q || data.from !== usual.from || data.to !== usual.to));
	/** The clients shown, when a search narrows them (billing them, not everyone). */
	let shownClients = $derived([...new Set(data.unbilled.map((u) => u.orgId))]);
	/** Those picked that are still shown (a search may hide some). */
	let chosen = $derived(picked.filter((id) => shownClients.includes(id)));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, from: undefined, to: undefined });
	}

	const unbilledView = new TableView(() => data.unbilled, {
		client: (u) => u.orgName,
		time: (u) => Number(u.time),
		products: (u) => Number(u.products),
		recurring: (u) => Number(u.recurring),
		projects: (u) => Number(u.projects),
		expenses: (u) => Number(u.expenses),
		total: (u) => Number(u.total)
	});
</script>

<PageTitle title="Billing" />

<div class="flex flex-col gap-5">
	<ModulePacksBanner
		module="billing"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Billing</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				What's ready to bill, by client, and the runs that billed it.
			</p>
		</div>
		<div class="ml-auto flex gap-2">
			<Button href={resolve('/(app)/billing/accounting')}>
				Accounting{#if data.syncErrors}<Badge tone="danger">{data.syncErrors}</Badge>{/if}
			</Button>
			{#if data.payroll}
				<Button href={resolve('/(app)/billing/payroll')}>Payroll Export</Button>
			{/if}
			<Button href={resolve('/(app)/billing/invoices')}><Receipt size={16} /> Invoices</Button>
		</div>
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search clients"
			placeholder="Search by client"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		{#if data.providers.length > 1}
			<FilterMenu
				label="Provider"
				icon={Building2}
				single
				options={data.providers}
				selected={[data.orgId]}
				onchange={(selected: string[]) => refilter({ org: selected[0] })}
			/>
		{/if}
		<DateRangeFilter
			label="Period"
			icon={CalendarRange}
			from={data.from}
			to={data.to}
			presets={PERIODS}
			clearable={false}
			onchange={(from: string, to: string) => refilter({ from, to })}
		/>
		{#if changed}
			<button
				type="button"
				class="text-[13px] font-semibold text-accent hover:underline"
				onclick={clearFilters}
			>
				Clear Filters
			</button>
		{/if}
	</div>

	{#if data.unbilled.length === 0}
		<EmptyState
			title={filtering ? 'No clients match' : 'Nothing to bill'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'No billable time, deliveries, recurring charges or project fees in this period.'}
		/>
	{:else}
		<form
			method="POST"
			action="?/run"
			use:enhance={() =>
				async ({ result, update }) => {
					if (result.type === 'failure') {
						const failed = result.data as { message?: string } | undefined;
						toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
					}
					await update({ reset: false });
				}}
		>
			<input type="hidden" name="orgId" value={data.orgId} />
			<input type="hidden" name="from" value={data.from} />
			<input type="hidden" name="to" value={data.to} />
			{#if filtering && chosen.length === 0}
				{#each shownClients as id (id)}
					<input type="hidden" name="clients" value={id} />
				{/each}
			{/if}
			{#each chosen.filter((id) => !unbilledView.shown.some((u) => u.orgId === id)) as id (id)}
				<!-- Picked on another page of the table. -->
				<input type="hidden" name="clients" value={id} />
			{/each}
			<Table view={unbilledView} noun="clients" aria-label="Unbilled">
				<thead>
					<tr>
						<Th class="w-10"><span class="sr-only">Bill</span></Th>
						<Th sort="client">Client</Th>
						<Th sort="time" align="right">Time</Th>
						<Th sort="products" align="right">Products</Th>
						<Th sort="recurring" align="right">Recurring</Th>
						<Th sort="projects" align="right">Projects</Th>
						<Th sort="expenses" align="right">Expenses</Th>
						<Th sort="total" align="right">Total</Th>
					</tr>
				</thead>
				<tbody>
					{#each unbilledView.shown as u (`${u.orgId}-${u.currency}`)}
						<tr>
							<td>
								<input
									type="checkbox"
									name="clients"
									value={u.orgId}
									checked={picked.includes(u.orgId)}
									onchange={(e) =>
										(picked = e.currentTarget.checked
											? [...picked, u.orgId]
											: picked.filter((id) => id !== u.orgId))}
									aria-label="Bill {u.orgName}"
								/>
							</td>
							<td class="font-semibold text-fg">{u.orgName}</td>
							<td class="text-right font-mono tabular-nums">
								{money(u.time, u.currency)}
							</td>
							<td class="text-right font-mono tabular-nums">
								{money(u.products, u.currency)}
							</td>
							<td class="text-right font-mono tabular-nums">
								{money(u.recurring, u.currency)}
							</td>
							<td class="text-right font-mono tabular-nums">
								{money(u.projects, u.currency)}
							</td>
							<td class="text-right font-mono tabular-nums">
								{money(u.expenses, u.currency)}
							</td>
							<td class="text-right font-mono font-semibold tabular-nums">
								{money(u.total, u.currency)}
							</td>
						</tr>
					{/each}
				</tbody>
				<tfoot>
					<tr class="border-t">
						<th scope="row" colspan="7" class="px-3 py-2.5 text-right font-semibold text-fg">
							Total
						</th>
						<td class="text-right font-mono font-semibold tabular-nums">
							{money(total, currency)}
						</td>
					</tr>
				</tfoot>
			</Table>
			{#if data.canWrite}
				<div class="mt-3 flex items-center gap-3">
					<Button type="submit" variant="primary">
						{chosen.length
							? `Bill ${chosen.length} Client${chosen.length === 1 ? '' : 's'}`
							: filtering
								? `Bill ${shownClients.length} Client${shownClients.length === 1 ? '' : 's'}`
								: 'Bill Everyone'}
					</Button>
					<span class="text-sm text-fg-subtle">
						Draft invoices are made for review; nothing is sent yet.
					</span>
				</div>
			{/if}
		</form>
	{/if}

	{#if data.runs.length}
		<Card title="Billing Runs">
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Billing runs">
				{#each data.runs as r (r.id)}
					<li class="flex items-center justify-between py-2">
						<span>
							{r.periodStart} to {r.periodEnd}
							<span class="text-fg-subtle">
								· {r.invoices} invoice{r.invoices === 1 ? '' : 's'}{r.createdByName
									? ` · ${r.createdByName}`
									: ''}
							</span>
						</span>
						<a
							href="{resolve('/(app)/billing/invoices')}?runId={r.id}"
							class="text-accent hover:underline"
						>
							Invoices
						</a>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

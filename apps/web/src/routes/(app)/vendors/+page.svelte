<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot, Plus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		CurrencySelect,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { VENDOR_CRITICALITY, criticalityTone, label } from '#lib/compliance/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let adding = $state(false);

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.filters.q);
	/** No status chosen lists the vendors in use. */
	const ACTIVE = 'active';
	const STATUSES = [
		{ value: ACTIVE, label: 'Active' },
		{ value: 'all', label: 'Include Turned Off' }
	];
	let filtering = $derived(Boolean(data.filters.q || data.filters.clientId || data.filters.all));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, client: undefined, all: undefined });
	}
</script>

<PageTitle title="Vendors" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Vendors</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				The companies you buy from and that you and your clients depend on: their contact and
				commercial details, orders, the clients using each, and vendor risk.
			</p>
		</div>
		<div class="ml-auto flex gap-2">
			{#if data.seeRisk}
				<Button href={resolve('/(app)/vendors/risk')}>Risk Register</Button>
			{/if}
			{#if data.canManage && data.providers.length > 0}
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> New Vendor
				</Button>
			{/if}
		</div>
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search vendors"
			placeholder="Search by name"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		{#if data.clients.length > 0}
			<FilterMenu
				label="Client"
				icon={Building2}
				single
				options={data.clients}
				selected={data.filters.clientId ? [data.filters.clientId] : []}
				onchange={(selected: string[]) => refilter({ client: selected[0] })}
			/>
		{/if}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATUSES}
			selected={[data.filters.all ? 'all' : ACTIVE]}
			onchange={(selected: string[]) => refilter({ all: selected[0] === 'all' ? 'on' : undefined })}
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
		{#if data.vendors.length === 0}
			<EmptyState
				title={filtering ? 'No vendors match' : 'No vendors'}
				description={filtering
					? 'Try another search, or clear the filters.'
					: 'None have been added yet: the distributors, suppliers and services you and your clients use.'}
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Vendors">
				{#each data.vendors as v (v.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href={resolve('/(app)/vendors/[id]', { id: v.id })}
								class="text-sm font-medium text-fg hover:underline"
							>
								{v.name}
							</a>
							<p class="truncate text-xs text-fg-subtle">
								{[
									v.email,
									v.phone,
									v.accountNumber ? `Account ${v.accountNumber}` : null,
									v.paymentTerms,
									v.clients ? `${v.clients} ${v.clients === 1 ? 'client' : 'clients'}` : null
								]
									.filter(Boolean)
									.join(' · ')}
							</p>
						</div>
						{#if !v.active}<Badge>Off</Badge>{/if}
						{#if v.openOrders > 0}<Badge tone="info">
								{v.openOrders}
								{v.openOrders === 1 ? 'open order' : 'open orders'}
							</Badge>{/if}
						{#if v.criticality}
							<Badge tone={criticalityTone(v.criticality)}>
								{label(VENDOR_CRITICALITY, v.criticality)}
							</Badge>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

<Dialog bind:open={adding} title="New Vendor">
	<form
		id="vendor-form"
		method="POST"
		action="?/create"
		class="grid gap-4 sm:grid-cols-2"
		use:enhance={toasted()}
	>
		{#if data.providers.length > 1}
			<Field label="Organization" for="vendor-org" class="sm:col-span-2">
				<Select id="vendor-org" name="orgId" options={data.providers} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={data.providers[0]?.value ?? ''} />
		{/if}
		<Field label="Name" for="vendor-name" class="sm:col-span-2">
			<Input id="vendor-name" name="name" required maxlength={200} />
		</Field>
		<Field label="Orders email" for="vendor-email">
			<Input id="vendor-email" name="email" type="email" />
		</Field>
		<Field label="Phone" for="vendor-phone">
			<Input id="vendor-phone" name="phone" />
		</Field>
		<Field label="Website" for="vendor-website">
			<Input id="vendor-website" name="website" />
		</Field>
		<Field label="Currency" for="vendor-currency">
			<CurrencySelect
				id="vendor-currency"
				name="currency"
				value={data.defaultCurrency}
				preferred={data.defaultCurrency}
			/>
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="vendor-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

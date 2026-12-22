<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot, Plus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select
	} from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { VENDOR_CRITICALITY, criticalityTone, label } from '#lib/compliance/labels.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let adding = $state(false);
	let vendorId = $state('');

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.filters.q);
	/** No status chosen lists the active ones. */
	const STATUS_OPTIONS = [
		{ value: 'active', label: 'Active' },
		{ value: 'offboarded', label: 'Including Offboarded' }
	];
	let filtering = $derived(
		Boolean(data.filters.q || data.filters.orgId || data.filters.offboarded)
	);
	function clearFilters() {
		query = '';
		refilter({ q: undefined, org: undefined, offboarded: undefined });
	}
</script>

<PageTitle title="Vendor Risk Register" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/vendors')} class="text-sm text-fg-muted hover:text-fg">Vendors</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Vendor Risk Register
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Third parties yours and your clients' data depends on: how critical each is, their reports
				and certificates, and the risks they bring.
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> Add a Vendor
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search vendors"
			placeholder="Search vendors, services and organizations"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		{#if data.orgs.length > 1}
			<FilterMenu
				label="Organization"
				icon={Building2}
				single
				options={data.orgs}
				selected={data.filters.orgId ? [data.filters.orgId] : []}
				onchange={(selected: string[]) => refilter({ org: selected[0] })}
			/>
		{/if}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATUS_OPTIONS}
			selected={[data.filters.offboarded ? 'offboarded' : 'active']}
			onchange={(selected: string[]) =>
				refilter({ offboarded: selected[0] === 'offboarded' ? 'on' : undefined })}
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
		{#if data.assessments.length === 0}
			<EmptyState
				title={filtering ? 'No vendors match' : 'No vendors'}
				description={filtering
					? 'Try another search, or clear the filters.'
					: 'None have been added yet.'}
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Vendor risk">
				{#each data.assessments as v (v.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href="{resolve('/(app)/vendors/[id]', { id: v.vendorId })}?tab=risk&org={v.orgId}"
								class="text-sm font-medium text-fg hover:underline"
							>
								{v.name}
							</a>
							<p class="text-xs text-fg-subtle">
								{v.orgName}{#if v.service}
									· {v.service}{/if} · {v.documents}
								{v.documents === 1 ? 'document' : 'documents'}{#if v.openRisks}
									· {v.openRisks} open {v.openRisks === 1 ? 'risk' : 'risks'}{/if}
							</p>
						</div>
						{#if v.status === 'offboarded'}<Badge>Offboarded</Badge>{/if}
						{#if v.expiredDocuments}<Badge tone="danger">Expired documents</Badge>{/if}
						{#if v.reviewDue}<Badge tone="warning">Review due</Badge>{/if}
						<Badge tone={criticalityTone(v.criticality)}>
							{label(VENDOR_CRITICALITY, v.criticality)}
						</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

<Dialog bind:open={adding} title="Add a Vendor">
	<form
		id="vendor-form"
		method="POST"
		action="?/create"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted()}
	>
		<Field label="Whose vendor" for="vendor-org" class="sm:col-span-2">
			<Select id="vendor-org" name="orgId" options={data.orgs} />
		</Field>
		<Field label="Vendor" for="vendor-pick" class="sm:col-span-2">
			<Select
				id="vendor-pick"
				name="vendorId"
				bind:value={vendorId}
				options={[{ value: '', label: 'A new vendor' }, ...data.directory]}
			/>
		</Field>
		{#if !vendorId}
			<Field label="Name" for="vendor-name">
				<Input id="vendor-name" name="name" required maxlength={200} />
			</Field>
			<Field label="Website" for="vendor-website">
				<Input id="vendor-website" name="website" type="url" maxlength={500} />
			</Field>
		{/if}
		<Field label="Criticality" for="vendor-criticality">
			<Select
				id="vendor-criticality"
				name="criticality"
				value="medium"
				options={[...VENDOR_CRITICALITY]}
			/>
		</Field>
		<Field label="What they provide" for="vendor-service">
			<Input id="vendor-service" name="service" maxlength={500} placeholder="Offsite backup" />
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="vendor-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

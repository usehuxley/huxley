<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { CircleDot, Plus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { picklistOptions } from '#lib/picklists/options.ts';
	import { LEAD_STATUSES, label, leadTone } from '#lib/sales/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let adding = $state(false);
	let errors = $derived(form?.errors ?? {});
	$effect(() => {
		if (form?.message) adding = true;
	});
	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.status));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, status: undefined });
	}
	const person = (l: { firstName?: string | null; lastName?: string | null }) =>
		[l.firstName, l.lastName].filter(Boolean).join(' ');
</script>

<PageTitle title="Leads · Sales" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/sales')} class="text-sm text-fg-muted hover:text-fg">← Pipeline</a>
			<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">Leads</h1>
			<p class="mt-1 text-sm text-fg-subtle">Who may buy, before there's a deal.</p>
		</div>
		{#if data.canWrite}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> New Lead
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search leads"
			placeholder="Company, person or email"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={[...LEAD_STATUSES]}
			selected={data.status ? [data.status] : []}
			onchange={(s: string[]) => refilter({ status: s[0] })}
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

	{#if data.leads.length === 0}
		<EmptyState
			title={filtering ? 'No leads match' : 'No leads'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'Leads you capture, or that arrive from forms and the API, show here.'}
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Leads">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Company</th>
						<th scope="col" class="px-4 py-2.5">Person</th>
						<th scope="col" class="px-4 py-2.5">Source</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5">Owner</th>
						<th scope="col" class="px-4 py-2.5 text-right">Added</th>
					</tr>
				</thead>
				<tbody>
					{#each data.leads as l (l.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/sales/leads/[id]', { id: l.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{l.companyName}
								</a>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">
								{person(l)}{#if l.email}<span class="block text-xs text-fg-subtle">
										{l.email}
									</span>{/if}
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{l.source ?? ''}</td>
							<td class="px-4 py-2.5">
								<Badge tone={leadTone(l.status)}>{label(LEAD_STATUSES, l.status)}</Badge>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{l.ownerName ?? ''}</td>
							<td class="px-4 py-2.5 text-right whitespace-nowrap text-fg-muted">
								{new Date(l.createdAt).toLocaleDateString()}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

<Dialog bind:open={adding} title="New Lead">
	<form id="lead-form" method="POST" action="?/create" class="flex flex-col gap-4" use:enhance>
		{#if data.providers.length > 1}
			<Field label="Captured by" for="orgId">
				<Select id="orgId" name="orgId" options={data.providers} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={data.providers[0]?.value ?? ''} />
		{/if}
		<Field label="Company" for="companyName" error={errors.companyName}>
			<Input id="companyName" name="companyName" required maxlength={200} />
		</Field>
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label="First name" for="firstName">
				<Input id="firstName" name="firstName" maxlength={100} />
			</Field>
			<Field label="Last name" for="lastName">
				<Input id="lastName" name="lastName" maxlength={100} />
			</Field>
		</div>
		<div class="grid gap-4 sm:grid-cols-2">
			<Field label="Email" for="email" error={errors.email}>
				<Input id="email" name="email" type="email" />
			</Field>
			<Field label="Phone" for="phone"><Input id="phone" name="phone" maxlength={50} /></Field>
		</div>
		<Field label="Source" for="source">
			<Select id="source" name="source" value="" options={picklistOptions(data.sources, null)} />
		</Field>
		{#if data.campaigns.length > 0}
			<Field label="Campaign" for="campaignId" error={errors.campaignId}>
				<Select
					id="campaignId"
					name="campaignId"
					value=""
					options={[{ value: '', label: 'None' }, ...data.campaigns]}
				/>
			</Field>
		{/if}
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="lead-form" variant="primary">Add Lead</Button>
	{/snippet}
</Dialog>

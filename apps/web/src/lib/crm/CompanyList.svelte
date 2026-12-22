<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import { CircleDot, Building2, Handshake, Plus } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		Input,
		SearchBox,
		Select,
		type FilterOption
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { RELATIONSHIPS, STATUSES, label, statusTone } from '#lib/crm/labels.ts';
	import type { components } from '@usehuxley/api-client';

	type Company = components['schemas']['CompanySummary'];

	// The clients list, or the providers list: the same table. The server
	// searches by name (`?q=`); status and relationship filter what it sent.
	// `parents` are where a new one can go: empty when you can't add one.
	let {
		kind,
		companies,
		search,
		parents = [],
		createError
	}: {
		kind: 'client' | 'provider';
		companies: Company[];
		search: string;
		parents?: { value: string; label: string }[];
		createError?: string;
	} = $props();

	let isClient = $derived(kind === 'client');
	let title = $derived(isClient ? 'Clients' : 'Providers');
	let noun = $derived(isClient ? 'clients' : 'providers');
	let one = $derived(isClient ? 'Client' : 'Provider');
	let canCreate = $derived(parents.length > 0);
	let adding = $state(false);
	let saving = $state(false);
	const href = (id: string) =>
		kind === 'client'
			? resolve('/(app)/clients/[id]', { id })
			: resolve('/(app)/providers/[id]', { id });

	// svelte-ignore state_referenced_locally
	let query = $state(search);
	let statusFilter: string[] = $state([]);
	let relationshipFilter: string[] = $state([]);

	const count = (f: (c: Company) => boolean) => companies.filter(f).length;
	const optionsOf = (list: { value: string; label: string }[], key: 'status' | 'relationship') =>
		list.map((o) => ({ ...o, count: count((c) => c[key] === o.value) })).filter((o) => o.count > 0);
	let statusOptions: FilterOption[] = $derived(optionsOf(STATUSES, 'status'));
	let relationshipOptions: FilterOption[] = $derived(optionsOf(RELATIONSHIPS, 'relationship'));

	let filtering = $derived(
		search !== '' || statusFilter.length > 0 || relationshipFilter.length > 0
	);
	let shown = $derived(
		companies.filter(
			(c) =>
				(!statusFilter.length || statusFilter.includes(c.status)) &&
				(!isClient || !relationshipFilter.length || relationshipFilter.includes(c.relationship))
		)
	);

	function clearFilters() {
		statusFilter = [];
		relationshipFilter = [];
		if (search || query) {
			query = '';
			refilter({ q: undefined });
		}
	}

	const TH =
		'border-b border-border px-2.5 py-2 text-xs font-bold whitespace-nowrap text-fg-subtle';
</script>

<PageTitle {title} />

<div class="flex flex-col">
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{title}</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				{isClient
					? 'Your clients, with their contacts and sites.'
					: 'The provider organizations you can see (yours among them), with their contacts and sites.'}
			</p>
		</div>
		{#if canCreate}
			<Button class="ml-auto" variant="primary" onclick={() => (adding = true)}>
				<Plus size={16} /> Add {one}
			</Button>
		{/if}
	</div>

	<div class="mb-2.5 flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search {noun}"
			placeholder="Search by name"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			options={statusOptions}
			bind:selected={statusFilter}
		/>
		{#if isClient}
			<FilterMenu
				label="Relationship"
				icon={Handshake}
				options={relationshipOptions}
				bind:selected={relationshipFilter}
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

	{#if shown.length === 0}
		<EmptyState
			title={filtering ? `No ${noun} match` : `No ${noun} yet`}
			description={filtering
				? 'Try another name, or clear the filters.'
				: canCreate
					? `${title} are the ${kind} organizations you can see. Use Add ${one} to add one.`
					: `${title} are the ${kind} organizations you can see.`}
		>
			{#snippet icon()}<Building2 size={20} />{/snippet}
		</EmptyState>
	{:else}
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full border-collapse text-sm" aria-label={title}>
				<thead>
					<tr>
						<th scope="col" class="{TH} text-left">Name</th>
						<th scope="col" class="{TH} text-left">Status</th>
						{#if isClient}
							<th scope="col" class="{TH} text-left">Relationship</th>
						{/if}
						<th scope="col" class="{TH} text-right">Contacts</th>
						<th scope="col" class="{TH} text-right">Sites</th>
					</tr>
				</thead>
				<tbody>
					{#each shown as company (company.orgId)}
						<tr class="border-b border-border last:border-b-0 hover:bg-surface-sunken">
							<td class="h-12 px-2.5">
								<a class="font-bold text-fg hover:underline" href={href(company.orgId)}>
									{company.name}
								</a>
							</td>
							<td class="px-2.5 whitespace-nowrap">
								<Badge tone={statusTone(company.status)}>{label(STATUSES, company.status)}</Badge>
							</td>
							{#if isClient}
								<td class="px-2.5 text-[13px] text-fg-muted">
									{label(RELATIONSHIPS, company.relationship)}
								</td>
							{/if}
							<td class="px-2.5 text-right text-[13px] text-fg-muted tabular-nums">
								{company.contacts}
							</td>
							<td class="px-2.5 text-right text-[13px] text-fg-muted tabular-nums">
								{company.sites}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>

{#if canCreate}
	<Dialog bind:open={adding} title="New {one}">
		<form
			id="company-create"
			method="POST"
			action="?/create"
			class="grid gap-4"
			use:enhance={() => {
				saving = true;
				return async ({ update }) => {
					saving = false;
					await update({ reset: false });
				};
			}}
		>
			<Field label="Name" for="company-name">
				<Input id="company-name" name="name" required maxlength={200} />
			</Field>
			{#if parents.length > 1}
				<Field
					label="Under"
					for="company-parent"
					hint={isClient
						? 'The organization it belongs to: usually yours.'
						: 'The provider it sits under: usually yours.'}
				>
					<Select id="company-parent" name="parentId" options={parents} />
				</Field>
			{:else}
				<input type="hidden" name="parentId" value={parents[0].value} />
			{/if}
			{#if createError}
				<p class="text-[13px] text-danger" role="alert">{createError}</p>
			{/if}
		</form>
		{#snippet footer()}
			<Button onclick={() => (adding = false)}>Cancel</Button>
			<Button type="submit" form="company-create" variant="primary" disabled={saving}>
				Add {one}
			</Button>
		{/snippet}
	</Dialog>
{/if}

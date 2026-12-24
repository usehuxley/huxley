<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import {
		CircleDot,
		Building2,
		Globe,
		Handshake,
		LayoutGrid,
		List,
		Map as MapIcon,
		MapPin,
		Phone,
		Plus,
		Ticket,
		Users
	} from '@lucide/svelte';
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
		toast,
		type FilterOption
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { RELATIONSHIPS, STATUSES, label, statusTone } from '#lib/crm/labels.ts';
	import { companyViewKey, initials, type CompanyView } from '#lib/crm/view.ts';
	import { untrack } from 'svelte';
	import type { components } from '@usehuxley/api-client';

	type Company = components['schemas']['CompanySummary'];

	// The clients list, or the providers list: the same table. The server
	// searches by name (`?q=`); status and relationship filter what it sent.
	// `parents` are where a new one can go: empty when you can't add one.
	// `view` is how you last laid it out (a list or cards), kept for you.
	let {
		kind,
		companies,
		search,
		parents = [],
		view: savedView = 'list',
		mapsOn = false,
		createError
	}: {
		kind: 'client' | 'provider';
		companies: Company[];
		search: string;
		parents?: { value: string; label: string }[];
		view?: CompanyView;
		/** Maps are on: offer the all-clients map (sc-295). */
		mapsOn?: boolean;
		createError?: string;
	} = $props();

	const VIEWS = [
		['list', 'List', List],
		['cards', 'Cards', LayoutGrid]
	] as const;
	let view: CompanyView = $state(untrack(() => savedView));
	let savingView: Promise<void> = Promise.resolve();
	/** Shows `next` and saves it as your preference, one save at a time. */
	function show(next: CompanyView) {
		if (next === view) return;
		view = next;
		const key = companyViewKey(kind);
		savingView = savingView.then(async () => {
			try {
				const res = await fetch(`/profile/ui-preferences/${key}`, {
					method: 'PUT',
					headers: { 'content-type': 'application/json' },
					body: JSON.stringify({ value: next })
				});
				if (!res.ok) throw new Error(String(res.status));
			} catch {
				toast.push({ title: 'Couldn’t save your view.', tone: 'danger' });
			}
		});
	}

	let isClient = $derived(kind === 'client');
	let title = $derived(isClient ? 'Clients' : 'Providers');
	let noun = $derived(isClient ? 'clients' : 'providers');
	let one = $derived(isClient ? 'Client' : 'Provider');
	let canCreate = $derived(parents.length > 0);
	// Open tickets come only where you may read tickets (sc-280): the list
	// has the column when any company has a count.
	let showTickets = $derived(companies.some((c) => c.openTickets != null));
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
		<div class="ml-auto flex flex-wrap items-center gap-2">
			{#if isClient && mapsOn}
				<Button href={resolve('/(app)/clients/map')}>
					<MapIcon size={16} /> Map
				</Button>
			{/if}
			{#if canCreate}
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> Add {one}
				</Button>
			{/if}
		</div>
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
		<div
			class="ml-auto flex rounded-control border border-border bg-surface p-0.5"
			role="group"
			aria-label="View"
		>
			{#each VIEWS as [value, text, Icon] (value)}
				<button
					type="button"
					class="flex h-7 items-center gap-1.5 rounded-[5px] px-2.5 text-[13px] {view === value
						? 'bg-bg text-fg shadow-sm'
						: 'text-fg-muted hover:text-fg'}"
					aria-pressed={view === value}
					onclick={() => show(value)}
				>
					<Icon size={15} />
					{text}
				</button>
			{/each}
		</div>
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
	{:else if view === 'cards'}
		<ul class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4" aria-label={title}>
			{#each shown as company (company.orgId)}
				<li
					class="relative flex flex-col gap-3 rounded-card border border-border bg-surface p-4 hover:border-border-strong"
				>
					<div class="flex items-start gap-3">
						<span
							class="flex size-10 shrink-0 items-center justify-center rounded-control bg-accent-soft text-sm font-bold text-accent"
							aria-hidden="true"
						>
							{initials(company.name)}
						</span>
						<div class="min-w-0 flex-1">
							<a
								class="line-clamp-2 font-bold text-fg after:absolute after:inset-0 after:content-[''] hover:underline"
								href={href(company.orgId)}
							>
								{company.name}
							</a>
							<div class="mt-1 flex flex-wrap items-center gap-1.5">
								<Badge tone={statusTone(company.status)}>{label(STATUSES, company.status)}</Badge>
								{#if isClient}
									<span class="text-[12.5px] text-fg-muted">
										{label(RELATIONSHIPS, company.relationship)}
									</span>
								{/if}
							</div>
						</div>
					</div>
					{#if company.website || company.phone}
						<div class="flex flex-col gap-1 text-[12.5px] text-fg-muted">
							{#if company.website}
								<span class="flex min-w-0 items-center gap-1.5">
									<Globe size={13} class="shrink-0 text-fg-subtle" />
									<span class="truncate">{company.website.replace(/^https?:\/\//, '')}</span>
								</span>
							{/if}
							{#if company.phone}
								<span class="flex items-center gap-1.5">
									<Phone size={13} class="shrink-0 text-fg-subtle" />
									{company.phone}
								</span>
							{/if}
						</div>
					{/if}
					<div
						class="mt-auto flex gap-4 border-t border-border pt-2.5 text-[12.5px] text-fg-muted tabular-nums"
					>
						<span class="flex items-center gap-1.5">
							<Users size={13} class="text-fg-subtle" />
							{company.contacts}
							{company.contacts === 1 ? 'contact' : 'contacts'}
						</span>
						<span class="flex items-center gap-1.5">
							<MapPin size={13} class="text-fg-subtle" />
							{company.sites}
							{company.sites === 1 ? 'site' : 'sites'}
						</span>
						{#if company.openTickets != null}
							<span class="flex items-center gap-1.5">
								<Ticket size={13} class="text-fg-subtle" />
								{company.openTickets} open
								{company.openTickets === 1 ? 'ticket' : 'tickets'}
							</span>
						{/if}
					</div>
				</li>
			{/each}
		</ul>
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
						{#if showTickets}
							<th scope="col" class="{TH} text-right">Open Tickets</th>
						{/if}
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
							{#if showTickets}
								<td class="px-2.5 text-right text-[13px] text-fg-muted tabular-nums">
									{company.openTickets ?? ''}
								</td>
							{/if}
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

<script lang="ts">
	import { resolve } from '$app/paths';
	import { Search } from '@lucide/svelte';
	import { Badge, Button, EmptyState, Input } from '@usehuxley/ui';
	import { RELATIONSHIPS, STATUSES, label, statusTone } from '#lib/crm/labels.ts';
	import type { components } from '@usehuxley/api-client';

	// The clients list, or the providers list: the same table.
	let {
		kind,
		companies,
		search
	}: {
		kind: 'client' | 'provider';
		companies: components['schemas']['CompanySummary'][];
		search: string;
	} = $props();

	let isClient = $derived(kind === 'client');
	let title = $derived(isClient ? 'Clients' : 'Providers');
	let noun = $derived(isClient ? 'clients' : 'providers');
	const href = (id: string) =>
		kind === 'client'
			? resolve('/(app)/clients/[id]', { id })
			: resolve('/(app)/providers/[id]', { id });
</script>

<svelte:head>
	<title>{title} · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">{title}</h1>
			<p class="mt-1 text-fg-muted">
				{isClient
					? 'Your clients, with their contacts and sites.'
					: 'The provider organizations you can see (yours among them), with their contacts and sites.'}
			</p>
		</div>
		<form method="GET" class="flex gap-2" role="search">
			<label for="q" class="sr-only">Search {noun}</label>
			<Input id="q" name="q" value={search} placeholder="Search by name" class="w-64" />
			<Button type="submit"><Search size={16} /> Search</Button>
		</form>
	</header>

	{#if companies.length === 0}
		<EmptyState
			title={search ? `No ${noun} match` : `No ${noun} yet`}
			description={search
				? 'Try another name.'
				: `${title} are the ${kind} organizations you can see. Add them under Settings → Organizations.`}
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label={title}>
				<thead
					class="border-b border-border bg-surface-sunken text-xs tracking-wide text-fg-muted uppercase"
				>
					<tr>
						<th scope="col" class="px-4 py-2.5 font-medium">Name</th>
						<th scope="col" class="px-4 py-2.5 font-medium">Status</th>
						{#if isClient}
							<th scope="col" class="px-4 py-2.5 font-medium">Relationship</th>
						{/if}
						<th scope="col" class="px-4 py-2.5 text-right font-medium">Contacts</th>
						<th scope="col" class="px-4 py-2.5 text-right font-medium">Sites</th>
					</tr>
				</thead>
				<tbody>
					{#each companies as company (company.orgId)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5 font-medium">
								<a class="text-fg hover:text-accent" href={href(company.orgId)}>
									{company.name}
								</a>
							</td>
							<td class="px-4 py-2.5">
								<Badge tone={statusTone(company.status)}>{label(STATUSES, company.status)}</Badge>
							</td>
							{#if isClient}
								<td class="px-4 py-2.5 text-fg-muted">
									{label(RELATIONSHIPS, company.relationship)}
								</td>
							{/if}
							<td class="px-4 py-2.5 text-right text-fg-muted tabular-nums">{company.contacts}</td>
							<td class="px-4 py-2.5 text-right text-fg-muted tabular-nums">{company.sites}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { CircleDot, Plus, Shapes } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Dialog,
		EmptyState,
		Field,
		FilterMenu,
		SearchBox,
		Select
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import CampaignFields from '#lib/marketing/CampaignFields.svelte';
	import {
		CAMPAIGN_KINDS,
		CAMPAIGN_STATUSES,
		campaignRef,
		campaignTone,
		label,
		money
	} from '#lib/marketing/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let adding = $state(false);
	let errors = $derived(form?.errors ?? {});
	$effect(() => {
		if (form?.message) adding = true;
	});
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	let filtering = $derived(Boolean(data.q || data.status || data.kind));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, status: undefined, kind: undefined });
	}
	const day = (d: string | null | undefined) =>
		d ? new Date(`${d}T00:00`).toLocaleDateString() : '';
</script>

<PageTitle title="Campaigns · Marketing" />

<div class="flex flex-col gap-5">
	<ModulePacksBanner
		module="marketing"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Campaigns</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Newsletters, events, webinars and ads, who they reached, and what they brought in.
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto flex gap-2">
				<Button href={resolve('/(app)/marketing/lists')}>Lists</Button>
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> New Campaign
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search campaigns"
			placeholder="Name or CMP number"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={[...CAMPAIGN_STATUSES]}
			selected={data.status ? [data.status] : []}
			onchange={(s: string[]) => refilter({ status: s[0] })}
		/>
		<FilterMenu
			label="Type"
			icon={Shapes}
			single
			options={[...CAMPAIGN_KINDS]}
			selected={data.kind ? [data.kind] : []}
			onchange={(s: string[]) => refilter({ kind: s[0] })}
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

	{#if data.campaigns.length === 0}
		<EmptyState
			title={filtering ? 'No campaigns match' : 'No Campaigns'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: 'Plan a newsletter, an event or a webinar, add the contacts it’s for, and track how they respond.'}
		/>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Campaigns">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Campaign</th>
						<th scope="col" class="px-4 py-2.5">Type</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5">Dates</th>
						<th scope="col" class="px-4 py-2.5 text-right">Members</th>
						<th scope="col" class="px-4 py-2.5 text-right">Responded</th>
						<th scope="col" class="px-4 py-2.5 text-right">Budget</th>
						<th scope="col" class="px-4 py-2.5">Owner</th>
					</tr>
				</thead>
				<tbody>
					{#each data.campaigns as c (c.id)}
						<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
							<td class="px-4 py-2.5">
								<a
									href={resolve('/(app)/marketing/campaigns/[id]', { id: c.id })}
									class="font-semibold text-fg hover:text-accent"
								>
									{c.name}
								</a>
								<span class="block font-mono text-xs text-fg-subtle">{campaignRef(c.number)}</span>
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{label(CAMPAIGN_KINDS, c.kind)}</td>
							<td class="px-4 py-2.5">
								<Badge tone={campaignTone(c.status)}>{label(CAMPAIGN_STATUSES, c.status)}</Badge>
							</td>
							<td class="px-4 py-2.5 whitespace-nowrap text-fg-muted">
								{day(c.startsOn)}{#if c.endsOn}
									– {day(c.endsOn)}{/if}
							</td>
							<td class="px-4 py-2.5 text-right tabular-nums">{c.members}</td>
							<td class="px-4 py-2.5 text-right tabular-nums">{c.responded}</td>
							<td class="px-4 py-2.5 text-right font-mono tabular-nums">
								{money(c.budget, c.currency)}
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{c.ownerName ?? ''}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

<Dialog bind:open={adding} title="New Campaign">
	<form id="campaign-form" method="POST" action="?/create" class="flex flex-col gap-4" use:enhance>
		{#if data.providers.length > 1}
			<Field label="Run by" for="orgId">
				<Select id="orgId" name="orgId" options={data.providers} />
			</Field>
		{:else}
			<input type="hidden" name="orgId" value={data.providers[0]?.value ?? ''} />
		{/if}
		<CampaignFields {errors} />
		{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="campaign-form" variant="primary">Add Campaign</Button>
	{/snippet}
</Dialog>

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { resolve } from '$app/paths';
	import { CircleDot, Plus } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import AgreementDialog from '#lib/agreements/AgreementDialog.svelte';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import { kindLabel } from '#lib/agreements/coverage.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let packMessage = $derived(form && 'packMessage' in form ? (form.packMessage ?? null) : null);
	let dialog: { start: (a: null) => void } | undefined = $state();

	// svelte-ignore state_referenced_locally
	let query = $state(data.filters.q);
	/** No status chosen lists drafts and active agreements. */
	const CURRENT = '';
	const STATUSES = [
		{ value: CURRENT, label: 'Current' },
		{ value: 'active', label: 'Active' },
		{ value: 'draft', label: 'Draft' },
		{ value: 'cancelled', label: 'Cancelled' },
		{ value: 'all', label: 'All' }
	];
	const STATUS_LABEL: Record<string, string> = {
		draft: 'Draft',
		active: 'Active',
		cancelled: 'Cancelled'
	};
	const tone = (s: string) => (s === 'active' ? 'success' : s === 'draft' ? 'warning' : 'neutral');
	let filtering = $derived(Boolean(data.filters.q || data.filters.status));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, status: undefined });
	}
	const date = (d: string) => new Date(`${d}T00:00:00`).toLocaleDateString();
</script>

<PageTitle title="Agreements" />

<div class="flex flex-col gap-5">
	{#if packMessage || data.setup.packs.some((p) => !p.active)}
		<div class="flex flex-col gap-2">
			<ModulePacksBanner
				module="contracts"
				packs={data.setup.packs}
				canInstall={data.setup.canInstall}
				message={packMessage}
			/>
		</div>
	{/if}
	<div class="flex flex-wrap items-start justify-between gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Agreements</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Every agreement you can see, across your clients and providers. Open one on its
				organization's page to change it.
			</p>
		</div>
		{#if data.canManage}
			<Button variant="primary" onclick={() => dialog?.start(null)}>
				<Plus size={16} /> New Agreement
			</Button>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search agreements"
			placeholder="Agreement or organization"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATUSES}
			selected={[data.filters.status]}
			onchange={(selected: string[]) => refilter({ status: selected[0] || undefined })}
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
		{#if data.agreements.length === 0}
			<EmptyState
				title={filtering ? 'No Agreements Match' : 'No Agreements'}
				description={filtering
					? 'Try another search, or clear the filters.'
					: data.canManage
						? 'Add one with New Agreement, or on a client’s or provider’s page, under Agreements.'
						: 'Agreements are added on a client’s or provider’s page, under Agreements.'}
			/>
		{:else}
			<ul class="divide-y divide-border" aria-label="Agreements">
				{#each data.agreements as a (a.id)}
					<li class="flex flex-wrap items-center gap-3 py-2.5">
						<div class="min-w-0 flex-1">
							<a
								href="{a.provider
									? resolve('/(app)/providers/[id]', { id: a.orgId })
									: resolve('/(app)/clients/[id]', { id: a.orgId })}?tab=agreements"
								class="text-sm font-medium text-fg hover:underline"
							>
								{a.name}
							</a>
							<p class="truncate text-xs text-fg-subtle">
								{[
									a.orgName,
									kindLabel(a.kind),
									a.endsOn
										? `${date(a.startsOn)} to ${date(a.endsOn)}`
										: `From ${date(a.startsOn)}`,
									a.autoRenew ? 'Renews automatically' : null
								]
									.filter(Boolean)
									.join(' · ')}
							</p>
						</div>
						<Badge tone={tone(a.status)}>{STATUS_LABEL[a.status] ?? a.status}</Badge>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

{#if data.canManage}
	<AgreementDialog
		bind:this={dialog}
		workTypes={data.workTypes}
		assetTypes={data.assetTypes}
		products={data.products}
		slaPolicies={data.slaPolicies}
		orgs={data.orgs}
		action="?/create"
		errors={form?.agreement && 'errors' in form.agreement ? (form.agreement.errors ?? {}) : {}}
	/>
{/if}

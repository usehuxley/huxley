<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { SvelteURLSearchParams } from 'svelte/reactivity';
	import {
		Boxes,
		Building2,
		CalendarClock,
		CircleDot,
		Plus,
		Printer,
		Radar,
		Shapes
	} from '@lucide/svelte';
	import { Badge, Button, EmptyState, FilterMenu, SearchBox } from '@usehuxley/ui';
	import { STATUSES, statusLabel, statusTone } from '#lib/assets/form.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import PrintTagsDialog from '#lib/assets/PrintTagsDialog.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	const withParams = (changes: Record<string, string | number | undefined>) => {
		const params = new SvelteURLSearchParams(page.url.search);
		for (const [key, value] of Object.entries(changes)) {
			if (value === undefined || value === '') params.delete(key);
			else params.set(key, String(value));
		}
		const query = params.toString();
		return `${resolve('/(app)/assets')}${query ? `?${query}` : ''}`;
	};

	// Search and filters are in the address: the server filters and pages.
	// svelte-ignore state_referenced_locally
	let query = $state(data.q);
	/** No status chosen lists the assets in use. */
	const IN_USE = 'in-use';
	const STATUS_OPTIONS = [{ value: IN_USE, label: 'In Use' }, ...STATUSES];
	const WARRANTY_OPTIONS = [
		{ value: '30', label: 'Ending in 30 Days' },
		{ value: '90', label: 'Ending in 90 Days' }
	];
	const one = (value: string) => (value ? [value] : []);
	const pickOne = (key: string) => (selected: string[]) =>
		refilter({ [key]: selected[0] === IN_USE ? undefined : selected[0] });
	let filtering = $derived(
		Boolean(data.q || data.orgId || data.typeId || data.status || data.warranty)
	);
	function clearFilters() {
		query = '';
		refilter({
			q: undefined,
			org: undefined,
			type: undefined,
			status: undefined,
			warranty: undefined
		});
	}

	// Assets picked for printing tags (on this page).
	let picked = $state<string[]>([]);
	let printing = $state(false);
	let pickedAssets = $derived(data.assets.filter((a) => picked.includes(a.id)));
	let allPicked = $derived(data.assets.length > 0 && pickedAssets.length === data.assets.length);
	const pick = (id: string, on: boolean) => {
		picked = on ? [...picked, id] : picked.filter((p) => p !== id);
	};
	let newHref = $derived(
		data.orgId ? `${resolve('/(app)/assets/new')}?org=${data.orgId}` : resolve('/(app)/assets/new')
	);

	const TH =
		'border-b border-border px-2.5 py-2 text-left text-xs font-bold whitespace-nowrap text-fg-subtle';
</script>

<PageTitle title="Assets" />

<div class="flex flex-col">
	{#if form?.packMessage || data.setup.packs.some((p) => !p.active)}
		<div class="mb-4 flex flex-col gap-2">
			<ModulePacksBanner
				module="cmdb"
				packs={data.setup.packs}
				canInstall={data.setup.canInstall}
				message={form?.packMessage ?? null}
			/>
		</div>
	{/if}
	<div class="mb-4 flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Assets</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				Your clients' devices, tenants, licenses and domains, and how they depend on each other.
			</p>
		</div>
		<div class="ml-auto flex flex-wrap items-center gap-2">
			<Button
				variant="secondary"
				disabled={pickedAssets.length === 0}
				onclick={() => (printing = true)}
				title={pickedAssets.length === 0 ? 'Pick the assets to print tags for' : undefined}
			>
				<Printer size={15} />
				{pickedAssets.length ? `Print Tags (${pickedAssets.length})` : 'Print Tags'}
			</Button>
			{#if data.canDiscover}
				<Button href={resolve('/(app)/assets/discovery')} variant="secondary">
					<Radar size={15} /> Discovery
				</Button>
			{/if}
			{#if data.canConfigure}
				<Button href={resolve('/(app)/assets/types')} variant="secondary">
					<Shapes size={15} /> Asset Types
				</Button>
			{/if}
			{#if data.canWrite}
				<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- resolved, with ?org= -->
				<Button href={newHref} variant="primary"><Plus size={15} /> New Asset</Button>
			{/if}
		</div>
	</div>

	<div class="mb-2.5 flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search assets"
			placeholder="Name, tag, serial, hostname, model"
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
				selected={one(data.orgId)}
				onchange={pickOne('org')}
			/>
		{/if}
		<FilterMenu
			label="Type"
			icon={Shapes}
			single
			options={data.types.map((t) => ({ value: t.id, label: t.name }))}
			selected={one(data.typeId)}
			onchange={pickOne('type')}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATUS_OPTIONS}
			selected={[data.status || IN_USE]}
			onchange={pickOne('status')}
		/>
		<FilterMenu
			label="Warranty"
			icon={CalendarClock}
			single
			options={WARRANTY_OPTIONS}
			selected={one(data.warranty)}
			onchange={pickOne('warranty')}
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

	{#if data.assets.length === 0}
		<EmptyState
			title={filtering ? 'No assets match' : 'No assets yet'}
			description={filtering
				? 'Try another search, or clear the filters.'
				: "Add a client's devices, tenants and licenses, or sync them from an RMM later."}
		>
			{#snippet icon()}<Boxes size={20} />{/snippet}
		</EmptyState>
	{:else}
		<div class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full border-collapse text-sm" aria-label="Assets">
				<thead>
					<tr>
						<th class="{TH} w-[30px]">
							<input
								type="checkbox"
								class="size-4 accent-accent"
								aria-label="Pick all assets on this page"
								checked={allPicked}
								onchange={(e) =>
									(picked = e.currentTarget.checked ? data.assets.map((a) => a.id) : [])}
							/>
						</th>
						<th class={TH}>Name</th>
						<th class="{TH} hidden sm:table-cell">Tag</th>
						<th class={TH}>Type</th>
						<th class={TH}>Client</th>
						<th class={TH}>Status</th>
						<th class="{TH} hidden md:table-cell">Serial</th>
						<th class="{TH} hidden md:table-cell">Used By</th>
						<th class="{TH} hidden lg:table-cell">Warranty Ends</th>
					</tr>
				</thead>
				<tbody>
					{#each data.assets as a (a.id)}
						<tr class="border-b border-border last:border-b-0 hover:bg-surface-sunken">
							<td class="h-12 px-2.5">
								<input
									type="checkbox"
									class="size-4 accent-accent"
									aria-label="Pick {a.name}"
									checked={picked.includes(a.id)}
									onchange={(e) => pick(a.id, e.currentTarget.checked)}
								/>
							</td>
							<td class="px-2.5">
								<a
									class="font-bold text-fg hover:underline"
									href={resolve('/(app)/assets/[id]', { id: a.id })}
								>
									{a.name}
								</a>
							</td>
							<td class="hidden px-2.5 font-mono text-xs text-fg-muted sm:table-cell">
								{a.assetTag}
							</td>
							<td class="px-2.5 text-[13px] text-fg-muted">{a.typeName}</td>
							<td class="px-2.5 text-[13px] text-fg-muted">{a.orgName}</td>
							<td class="px-2.5 whitespace-nowrap">
								<Badge tone={statusTone(a.status)}>{statusLabel(a.status)}</Badge>
							</td>
							<td class="hidden px-2.5 font-mono text-xs text-fg-muted md:table-cell">
								{a.serialNumber}
							</td>
							<td class="hidden px-2.5 text-[13px] text-fg-muted md:table-cell">
								{a.contactName ?? ''}
							</td>
							<td class="hidden px-2.5 text-[13px] text-fg-muted lg:table-cell">
								{a.warrantyEndsOn ?? ''}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}

	{#if data.pages > 1}
		<div class="mt-3 flex items-center justify-between text-sm text-fg-muted">
			<span>Page {data.page} of {data.pages} · {data.total} assets</span>
			<div class="flex gap-2">
				<!-- eslint-disable svelte/no-navigation-without-resolve -- this page with a new query -->
				{#if data.page > 1}<Button href={withParams({ page: data.page - 1 })} size="sm">
						Previous
					</Button>{/if}
				{#if data.page < data.pages}<Button href={withParams({ page: data.page + 1 })} size="sm">
						Next
					</Button>{/if}
				<!-- eslint-enable svelte/no-navigation-without-resolve -->
			</div>
		</div>
	{/if}
</div>

<PrintTagsDialog
	bind:open={printing}
	assetIds={pickedAssets.map((a) => a.id)}
	untagged={pickedAssets.filter((a) => !a.assetTag).length}
	formats={data.labelFormats}
	canWrite={data.canWrite}
/>

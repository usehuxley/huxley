<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import { Building2, CircleDot, Flame, Plus, Tags } from '@lucide/svelte';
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
	import { RISK_STATUSES, band, cellClass } from '#lib/compliance/risk.ts';
	import { label } from '#lib/compliance/labels.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	// Opened from a vendor: add a risk about it.
	// svelte-ignore state_referenced_locally
	let adding = $state(!!data.filters.vendorId && data.canManage);
	// svelte-ignore state_referenced_locally
	let orgId = $state(data.filters.orgId || data.orgs[0]?.value || '');
	let orgVendors = $derived(data.vendors.filter((v) => v.orgId === orgId));
	let matrixId = $state('');
	let matrix = $derived(
		data.matrices.find((m) => m.id === matrixId) ??
			data.matrices.find((m) => m.isDefault) ??
			data.matrices[0]
	);
	// The heat map uses the default matrix's levels.
	let heat = $derived(data.matrices.find((m) => m.isDefault) ?? data.matrices[0]);
	const count = (l: number, i: number) =>
		data.heatMap.find((c) => c.likelihood === l && c.impact === i)?.count ?? 0;

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.filters.q);
	/** No status chosen lists those not closed. */
	const OPEN = 'open';
	const STATUS_OPTIONS = [{ value: OPEN, label: 'Open' }, ...RISK_STATUSES];
	let filtering = $derived(
		Boolean(
			data.filters.q ||
			data.filters.orgId ||
			data.filters.status ||
			data.filters.overAppetite ||
			data.filters.vendorId
		)
	);
	function clearFilters() {
		query = '';
		refilter({
			q: undefined,
			org: undefined,
			status: undefined,
			over: undefined,
			vendor: undefined
		});
	}
	type Tone = 'success' | 'warning' | 'danger' | 'info' | 'neutral';
	const tone = (t: string | null | undefined): Tone =>
		t === 'success' || t === 'warning' || t === 'danger' || t === 'info' ? t : 'neutral';
</script>

<PageTitle title="Risks" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Risks</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				The risk register: each client's risks (and your own), scored before and after treatment.
			</p>
		</div>
		{#if data.canManage || data.canManageCategories}
			<div class="ml-auto flex gap-2">
				{#if data.canManageCategories}
					<Button href={resolve('/(app)/compliance/risks/categories')}>
						<Tags size={16} /> Risk Categories
					</Button>
				{/if}
				{#if data.canManage}
					<Button variant="primary" onclick={() => (adding = true)}>
						<Plus size={16} /> Add a Risk
					</Button>
				{/if}
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search risks"
			placeholder="Search titles, categories and organizations"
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
			selected={[data.filters.status || OPEN]}
			onchange={(selected: string[]) =>
				refilter({ status: selected[0] === OPEN ? undefined : selected[0] })}
		/>
		<FilterMenu
			label="Appetite"
			icon={Flame}
			single
			options={[{ value: 'on', label: 'Above Appetite' }]}
			selected={data.filters.overAppetite ? ['on'] : []}
			onchange={(selected: string[]) => refilter({ over: selected[0] })}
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

	<div class="grid gap-5 lg:grid-cols-[auto_1fr]">
		{#if heat}
			<Card title="Heat Map" description="Current scores (residual where scored).">
				<table class="text-center text-xs" aria-label="Heat map">
					<tbody>
						{#each [...heat.likelihood].reverse() as l (l.value)}
							<tr>
								<th scope="row" class="pr-2 text-right font-normal text-fg-muted">{l.label}</th>
								{#each heat.impact as i (i.value)}
									{@const n = count(l.value, i.value)}
									<td
										class="h-10 w-12 border border-surface {cellClass(
											band(heat, l.value * i.value)?.tone
										)}"
										aria-label="{l.label}, {i.label}: {n}"
									>
										{n || ''}
									</td>
								{/each}
							</tr>
						{/each}
						<tr>
							<td></td>
							{#each heat.impact as i (i.value)}
								<th scope="col" class="w-12 pt-1 font-normal text-fg-muted">{i.label}</th>
							{/each}
						</tr>
					</tbody>
				</table>
				<p class="mt-2 text-xs text-fg-subtle">Likelihood up, impact across.</p>
			</Card>
		{/if}

		<Card>
			{#if data.risks.length === 0}
				<EmptyState
					title={filtering ? 'No risks match' : 'No risks'}
					description={filtering
						? 'Try another search, or clear the filters.'
						: "Nothing's been recorded yet."}
				/>
			{:else}
				<ul class="divide-y divide-border" aria-label="Risks">
					{#each data.risks as r (r.id)}
						<li class="flex flex-wrap items-center gap-3 py-2.5">
							<div class="min-w-0 flex-1">
								<a
									href={resolve('/(app)/compliance/risks/[id]', { id: r.id })}
									class="text-sm font-medium text-fg hover:underline"
								>
									{r.title}
								</a>
								<p class="text-xs text-fg-subtle">
									{r.orgName}{#if r.programName}
										· {r.programName}{/if} · {label(RISK_STATUSES, r.status)}{#if r.ownerName}
										· {r.ownerName}{/if}
								</p>
							</div>
							{#if r.reviewDue}<Badge tone="warning">Review due</Badge>{/if}
							{#if r.overAppetite}<Badge tone="danger">Above appetite</Badge>{/if}
							<Badge tone={tone(r.current.tone)}>
								{r.current.band ?? 'Score'} · {r.current.value}
							</Badge>
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
	</div>
</div>

<Dialog bind:open={adding} title="Add a Risk">
	<form
		id="risk-form"
		method="POST"
		action="?/create"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted()}
	>
		<Field label="Organization" for="risk-org" class="sm:col-span-2">
			<Select id="risk-org" name="orgId" bind:value={orgId} options={data.orgs} />
		</Field>
		{#if orgVendors.length > 0}
			<Field label="About a vendor" for="risk-vendor" class="sm:col-span-2">
				<Select
					id="risk-vendor"
					name="vendorId"
					value={data.filters.vendorId}
					options={[{ value: '', label: 'No' }, ...orgVendors]}
				/>
			</Field>
		{/if}
		<Field label="Risk" for="risk-title" class="sm:col-span-2">
			<Input
				id="risk-title"
				name="title"
				required
				maxlength={300}
				placeholder="Ransomware on the file server"
			/>
		</Field>
		<Field label="Description" for="risk-description" class="sm:col-span-2">
			<Input id="risk-description" name="description" maxlength={10000} />
		</Field>
		{#if data.matrices.length > 1}
			<Field label="Matrix" for="risk-matrix" class="sm:col-span-2">
				<Select
					id="risk-matrix"
					name="matrixId"
					bind:value={matrixId}
					options={data.matrices.map((m) => ({ value: m.id, label: m.name }))}
				/>
			</Field>
		{/if}
		{#if matrix}
			<Field label="Likelihood" for="risk-likelihood">
				<Select
					id="risk-likelihood"
					name="likelihood"
					options={matrix.likelihood.map((l) => ({
						value: String(l.value),
						label: `${l.value} · ${l.label}`
					}))}
				/>
			</Field>
			<Field label="Impact" for="risk-impact">
				<Select
					id="risk-impact"
					name="impact"
					options={matrix.impact.map((l) => ({
						value: String(l.value),
						label: `${l.value} · ${l.label}`
					}))}
				/>
			</Field>
		{/if}
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="risk-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

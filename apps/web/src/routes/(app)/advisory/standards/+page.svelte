<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/lists/enhance.ts';
	import { resolve } from '$app/paths';
	import { CircleDot, Folder, Plus } from '@lucide/svelte';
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
	import { PRIORITIES, labelOf } from '#lib/advisory/labels.ts';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let adding = $state(false);
	const tone = (p: string) => (p === 'critical' ? 'danger' : p === 'high' ? 'warning' : 'neutral');
	let tierName = $derived(new Map(data.tiers.map((t) => [t.id, t.name])));

	// Search and filters are in the address: the server filters.
	// svelte-ignore state_referenced_locally
	let query = $state(data.filters.q);
	/** No status chosen lists the active ones. */
	const STATUS_OPTIONS = [
		{ value: 'active', label: 'Active' },
		{ value: 'retired', label: 'Including Retired' }
	];
	let filtering = $derived(
		Boolean(data.filters.q || data.filters.category || data.filters.retired)
	);
	function clearFilters() {
		query = '';
		refilter({ q: undefined, category: undefined, retired: undefined });
	}
</script>

<PageTitle title="Standards" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Standards</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				Your best practices, in business language, that clients are reviewed against. The MSP
				standards library pack is a starting point; edit them to make them yours.
			</p>
		</div>
		{#if data.canManage}
			<div class="ml-auto">
				<Button variant="primary" onclick={() => (adding = true)}>
					<Plus size={16} /> Add a Standard
				</Button>
			</div>
		{/if}
	</div>

	<div class="flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search standards"
			placeholder="Search questions, keys and categories"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Category"
			icon={Folder}
			single
			options={data.categories.map((c) => ({ value: c, label: c }))}
			selected={data.filters.category ? [data.filters.category] : []}
			onchange={(selected: string[]) => refilter({ category: selected[0] })}
		/>
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATUS_OPTIONS}
			selected={[data.filters.retired ? 'retired' : 'active']}
			onchange={(selected: string[]) =>
				refilter({ retired: selected[0] === 'retired' ? 'on' : undefined })}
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

	<div class="grid gap-5 lg:grid-cols-[1fr_20rem]">
		<Card>
			{#if data.standards.length === 0}
				<EmptyState
					title={filtering ? 'No standards match' : 'No standards'}
					description={filtering
						? 'Try another search, or clear the filters.'
						: 'Install the MSP standards library from Settings → Packs, or add your own.'}
				/>
			{:else}
				<ul class="divide-y divide-border" aria-label="Standards">
					{#each data.standards as s (s.id)}
						<li class="flex flex-wrap items-center gap-3 py-2.5">
							<div class="min-w-0 flex-1">
								<a
									href={resolve('/(app)/advisory/standards/[id]', { id: s.id })}
									class="text-sm font-medium text-fg hover:underline"
								>
									{s.question}
								</a>
								<p class="text-xs text-fg-subtle">
									{s.category} · <span class="font-mono">{s.key}</span>{#if s.tierIds.length > 0}
										· {s.tierIds.map((t) => tierName.get(t) ?? 'a tier').join(', ')} only{/if}
								</p>
							</div>
							{#if !s.active}<Badge>Retired</Badge>{/if}
							{#if s.edited}<Badge tone="info">Edited</Badge>{/if}
							<Badge tone={tone(s.priority)}>{labelOf(PRIORITIES, s.priority)}</Badge>
						</li>
					{/each}
				</ul>
			{/if}
		</Card>

		<Card title="Service Tiers" description="Tiers decide which standards apply to a client.">
			{#if data.tiers.length > 0}
				<ul class="mb-3 divide-y divide-border text-sm" aria-label="Tiers">
					{#each data.tiers as t (t.id)}
						<li class="py-1.5">
							{#if data.canManage}
								<form
									method="POST"
									action="?/tier"
									class="flex items-center gap-2"
									use:enhance={toasted()}
								>
									<input type="hidden" name="tierId" value={t.id} />
									<input type="hidden" name="position" value={t.position} />
									<label class="sr-only" for="tier-{t.id}">Tier name</label>
									<Input id="tier-{t.id}" name="name" required maxlength={100} value={t.name} />
									<span class="text-xs whitespace-nowrap text-fg-subtle">{t.clients} clients</span>
									<Button type="submit" size="sm">Save</Button>
								</form>
								<form method="POST" action="?/deleteTier" use:enhance={toasted()}>
									<input type="hidden" name="tierId" value={t.id} />
									<Button type="submit" variant="ghost" size="sm">Remove {t.name}</Button>
								</form>
							{:else}
								<span class="text-fg">{t.name}</span>
								<span class="text-xs text-fg-subtle">· {t.clients} clients</span>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
			{#if data.canManage}
				<form method="POST" action="?/tier" class="flex items-end gap-2" use:enhance={toasted()}>
					<input type="hidden" name="position" value={data.tiers.length} />
					<Field label="New tier" for="tier-new" class="flex-1">
						<Input id="tier-new" name="name" required maxlength={100} placeholder="Premium" />
					</Field>
					<Button type="submit">Add</Button>
				</form>
			{/if}
		</Card>
	</div>
</div>

{#if data.tiers.length > 0 && data.templates.length > 0}
	<div class="mt-5">
		<Card
			title="Business Review Cadence"
			description="How often each tier gets each kind of review, in months. The Business review cadence pack prepares them ahead of time."
		>
			<div class="overflow-x-auto">
				<table class="text-sm" aria-label="Review cadence">
					<thead>
						<tr>
							<th scope="col" class="pr-4 text-left font-medium text-fg-muted">Tier</th>
							{#each data.templates as tp (tp.id)}<th
									scope="col"
									class="px-2 text-left font-medium text-fg-muted"
								>
									{tp.name}
								</th>{/each}
						</tr>
					</thead>
					<tbody>
						{#each data.tiers as tier (tier.id)}
							<tr>
								<th scope="row" class="py-1 pr-4 text-left font-normal text-fg">{tier.name}</th>
								{#each data.templates as tp (tp.id)}
									{@const c = data.cadences.find(
										(x) => x.tierId === tier.id && x.templateId === tp.id
									)}
									<td class="px-2 py-1">
										<form
											method="POST"
											action="?/cadence"
											class="flex items-center gap-1"
											use:enhance={toasted()}
										>
											<input type="hidden" name="tierId" value={tier.id} />
											<input type="hidden" name="templateId" value={tp.id} />
											<label class="sr-only" for="cad-{tier.id}-{tp.id}">
												{tier.name}: {tp.name} every (months)
											</label>
											<select
												id="cad-{tier.id}-{tp.id}"
												name="everyMonths"
												disabled={!data.canManage}
												class="rounded-control border border-border-strong bg-surface px-2 py-1 text-sm text-fg"
												onchange={(e) => e.currentTarget.form?.requestSubmit()}
											>
												<option value="" selected={!c}>Never</option>
												{#each [1, 3, 6, 12] as m (m)}<option
														value={m}
														selected={c?.everyMonths === m}
													>
														Every {m}
														{m === 1 ? 'month' : 'months'}
													</option>{/each}
											</select>
										</form>
									</td>
								{/each}
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</Card>
	</div>
{/if}

<div class="mt-5">
	<Card
		title="Hardware Lifecycle"
		description="When each kind of asset is due for replacement, and what a replacement costs. These feed clients' budgets and replacement recommendations."
	>
		<ul class="divide-y divide-border" aria-label="Lifecycle rules">
			{#each data.rules as r (r.assetTypeId)}
				<li class="py-2">
					<form
						method="POST"
						action="?/rule"
						class="flex flex-wrap items-end gap-2"
						use:enhance={toasted()}
					>
						<input type="hidden" name="assetTypeId" value={r.assetTypeId} />
						<span class="w-40 text-sm font-medium text-fg">{r.assetType}</span>
						<fieldset class="contents" disabled={!data.canManage}>
							<Field label="Replace after (years)" for="ly-{r.assetTypeId}">
								<Input
									id="ly-{r.assetTypeId}"
									name="years"
									type="number"
									min="1"
									max="20"
									value={r.replaceAfterYears == null ? '' : String(r.replaceAfterYears)}
								/>
							</Field>
							<Field label="Replacement cost" for="lc-{r.assetTypeId}">
								<Input
									id="lc-{r.assetTypeId}"
									name="cost"
									inputmode="decimal"
									value={r.replacementCost ?? ''}
								/>
							</Field>
							<label class="flex items-center gap-2 pb-2 text-sm text-fg">
								<input type="checkbox" name="atWarrantyEnd" checked={r.atWarrantyEnd} /> Or when the warranty
								ends
							</label>
							{#if data.canManage}<Button type="submit" size="sm">Save</Button>{/if}
						</fieldset>
						{#if r.replacementProduct}<span class="text-xs text-fg-subtle">
								Priced from {r.replacementProduct}
							</span>{/if}
					</form>
				</li>
			{/each}
		</ul>
	</Card>
</div>

<Dialog bind:open={adding} title="Add a Standard">
	<form
		id="standard-form"
		method="POST"
		action="?/create"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={toasted()}
	>
		<Field label="Key" for="sd-key">
			<Input id="sd-key" name="key" required maxlength={100} placeholder="identity.mfa-everyone" />
		</Field>
		<Field label="Category" for="sd-category">
			<Input id="sd-category" name="category" required maxlength={100} list="sd-categories" />
			<datalist id="sd-categories">
				{#each data.categories as c (c)}<option value={c}></option>{/each}
			</datalist>
		</Field>
		<Field label="Question" for="sd-question" class="sm:col-span-2">
			<Input id="sd-question" name="question" required maxlength={500} />
		</Field>
		<Field label="Priority" for="sd-priority">
			<Select id="sd-priority" name="priority" value="medium" options={[...PRIORITIES]} />
		</Field>
		<Field label="Review every (days)" for="sd-interval">
			<Input
				id="sd-interval"
				name="reviewIntervalDays"
				type="number"
				min="30"
				max="1095"
				value="365"
			/>
		</Field>
	</form>
	{#snippet footer()}
		<Button onclick={() => (adding = false)}>Cancel</Button>
		<Button type="submit" form="standard-form" variant="primary">Add It</Button>
	{/snippet}
</Dialog>

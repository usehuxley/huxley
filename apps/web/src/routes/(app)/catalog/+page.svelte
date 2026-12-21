<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { page } from '$app/state';
	import { CircleDot, Package, Plus, Shapes, Tag, Trash2, TriangleAlert } from '@lucide/svelte';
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
		Select,
		toast,
		CurrencySelect
	} from '@usehuxley/ui';
	import { refilter, searchSoon } from '#lib/lists/query.ts';
	import type { components } from '@usehuxley/api-client';
	import type { PageProps } from './$types';

	type Product = components['schemas']['CatalogProduct'];
	type Kind = components['schemas']['CatalogKind'];
	type Billing = components['schemas']['CatalogBilling'];

	let { data, form }: PageProps = $props();
	let canManage = $derived(data.user.grantedPermissions.includes('catalog:manage'));
	// Costs come only to those who may see them (cost:read); others neither
	// see nor set them (the server keeps a product's cost as it is).
	let seesCosts = $derived(data.user.grantedPermissions.includes('cost:read'));
	let orgName = $derived(new Map(data.orgs.map((o) => [o.id, o.name])));
	let manyOrgs = $derived(new Set(data.products.map((p) => p.orgId)).size > 1);

	const KINDS: { value: Kind; label: string }[] = [
		{ value: 'product', label: 'Product' },
		{ value: 'service', label: 'Service' },
		{ value: 'bundle', label: 'Bundle' }
	];
	const BILLING: { value: Billing; label: string }[] = [
		{ value: 'one_time', label: 'One time' },
		{ value: 'monthly', label: 'Monthly' },
		{ value: 'quarterly', label: 'Quarterly' },
		{ value: 'annual', label: 'Annual' }
	];
	const billingLabel = (b: Billing) => BILLING.find((x) => x.value === b)?.label ?? b;

	function money(amount: string | null | undefined, currency: string): string {
		if (amount === null || amount === undefined || amount === '') return '—';
		const n = Number(amount);
		try {
			return new Intl.NumberFormat(undefined, {
				style: 'currency',
				currency,
				maximumFractionDigits: 4
			}).format(n);
		} catch {
			return `${amount} ${currency}`;
		}
	}

	// Filters: words, kind, category, and whether retired ones show. They
	// are kept in the address (the whole catalog is here, so they apply
	// as you type and pick, without loading it again).
	let query = $state(page.url.searchParams.get('q') ?? '');
	let kindFilter = $derived(page.url.searchParams.get('kind') ?? '');
	let category = $derived(page.url.searchParams.get('category') ?? '');
	/** `offered` (no choice), `retired` or `all`. */
	const OFFERED = 'offered';
	const STATE_OPTIONS = [
		{ value: OFFERED, label: 'Offered' },
		{ value: 'retired', label: 'Retired' },
		{ value: 'all', label: 'All' }
	];
	let offered = $derived(page.url.searchParams.get('state') || OFFERED);
	let categories = $derived(
		[...new Set(data.products.map((p) => p.category).filter((c): c is string => !!c))].sort()
	);
	let filtering = $derived(Boolean(query.trim() || kindFilter || category || offered !== OFFERED));
	function clearFilters() {
		query = '';
		refilter({ q: undefined, kind: undefined, category: undefined, state: undefined });
	}
	/**
	 * A form action that keeps the list's search and filters in the address
	 * (for a submission without JavaScript; with it, `done` stays on the page).
	 */
	const action = (name: string) => {
		const query = page.url.searchParams.toString();
		return query ? `?${query}&/${name}` : `?/${name}`;
	};
	let shown = $derived(
		data.products.filter((p) => {
			const q = query.trim().toLowerCase();
			if (q && !p.name.toLowerCase().includes(q) && !p.sku.toLowerCase().startsWith(q))
				return false;
			if (kindFilter && p.kind !== kindFilter) return false;
			if (category && p.category !== category) return false;
			return offered === 'all' || p.active === (offered === OFFERED);
		})
	);

	// The product being added or changed.
	let open = $state(false);
	let editing = $state<Product | null>(null);
	let orgId = $state('');
	let sku = $state('');
	let name = $state('');
	let description = $state('');
	let kind = $state<Kind>('product');
	let productCategory = $state('');
	let vendorId = $state('');
	let unmatchedVendor = $state('');
	let dismissUnmatched = $state(false);
	let manufacturerPart = $state('');
	let unit = $state('each');
	let currency = $state('USD');
	let cost = $state('');
	let price = $state('');
	let billing = $state<Billing>('one_time');
	let taxable = $state(true);
	let active = $state(true);
	let parts: { productId: string; quantity: string }[] = $state([]);
	let errors: Record<string, string> = $derived(
		form && 'errors' in form ? (form.errors ?? {}) : {}
	);
	let partOptions = $derived([
		{ value: '', label: 'Choose a product' },
		...data.products
			.filter((p) => p.kind !== 'bundle' && p.orgId === orgId && p.id !== editing?.id)
			.map((p) => ({ value: p.id, label: `${p.name} (${p.sku})` }))
	]);

	// Vendors are a provider's (the vendors directory): a product picks one
	// of its organization's provider's.
	let orgsById = $derived(new Map(data.orgs.map((o) => [o.id, o])));
	function providerOf(id: string): string | null {
		let o = orgsById.get(id);
		while (o && o.kind !== 'provider') o = o.parentId ? orgsById.get(o.parentId) : undefined;
		return o?.id ?? null;
	}
	let vendorOptions = $derived.by(() => {
		const provider = providerOf(orgId);
		const options = data.vendors
			.filter((v) => !provider || v.orgId === provider)
			.map((v) => ({ value: v.id, label: v.name }));
		// The product's own vendor, even if it's turned off or out of sight.
		const own = editing?.vendorId;
		if (own && !options.some((o) => o.value === own))
			options.unshift({ value: own, label: editing?.vendorName ?? 'Its vendor' });
		return [{ value: '', label: 'No vendor' }, ...options];
	});

	function edit(p: Product | null) {
		editing = p;
		orgId = p?.orgId ?? data.orgs[0]?.id ?? '';
		sku = p?.sku ?? '';
		name = p?.name ?? '';
		description = p?.description ?? '';
		kind = p?.kind ?? 'product';
		productCategory = p?.category ?? '';
		vendorId = p?.vendorId ?? '';
		unmatchedVendor = p?.unmatchedVendor ?? '';
		dismissUnmatched = false;
		manufacturerPart = p?.manufacturerPart ?? '';
		unit = p?.unit ?? 'each';
		currency = p?.currency ?? data.defaultCurrency;
		cost = p?.cost ?? '';
		price = p?.price ?? '';
		billing = p?.billing ?? 'one_time';
		taxable = p?.taxable ?? true;
		active = p?.active ?? true;
		parts = (p?.components ?? []).map((c) => ({ productId: c.productId, quantity: c.quantity }));
		open = true;
	}

	let productJson = $derived(
		JSON.stringify({
			sku,
			name,
			description,
			kind,
			category: productCategory || null,
			vendorId: vendorId || null,
			dismissUnmatchedVendor: dismissUnmatched,
			manufacturerPart: manufacturerPart || null,
			unit,
			currency,
			cost: cost || null,
			price: price || null,
			billing,
			taxable,
			active,
			components: kind === 'bundle' ? parts.filter((c) => c.productId) : [],
			...(editing ? { version: editing.version } : {})
		})
	);

	const done =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			// Stay on the page as it is now: a search typed while this was
			// saving has changed the address, and following the result to
			// where it was sent from would undo that search.
			await update({ reset: false, navigate: false });
			if (result.type === 'success') {
				const saved = (result.data as { saved?: string } | undefined)?.saved ?? 'Saved.';
				toast.push({ title: saved, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failure = result.data as { message?: string } | undefined;
				toast.push({ title: failure?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Catalog" />

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Catalog</h1>
			<p class="mt-1 text-sm text-fg-muted">
				The products and services you sell, and bundles of them, with their costs and prices.
			</p>
		</div>
		{#if canManage}
			<Button onclick={() => edit(null)}><Plus size={16} /> New Product</Button>
		{/if}
	</header>

	<div class="-mb-3.5 flex flex-wrap items-center gap-2" role="search">
		<SearchBox
			label="Search the catalog"
			placeholder="Name or SKU"
			class="w-72"
			bind:value={query}
			oninput={searchSoon}
			onsubmit={(q: string) => refilter({ q })}
		/>
		<FilterMenu
			label="Kind"
			icon={Shapes}
			single
			options={KINDS}
			selected={kindFilter ? [kindFilter] : []}
			onchange={(s: string[]) => refilter({ kind: s[0] })}
		/>
		{#if categories.length > 0}
			<FilterMenu
				label="Category"
				icon={Tag}
				single
				options={categories.map((c) => ({ value: c, label: c }))}
				selected={category ? [category] : []}
				onchange={(s: string[]) => refilter({ category: s[0] })}
			/>
		{/if}
		<FilterMenu
			label="Status"
			icon={CircleDot}
			single
			options={STATE_OPTIONS}
			selected={[offered]}
			onchange={(s: string[]) => refilter({ state: s[0] === OFFERED ? undefined : s[0] })}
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
		{#if shown.length === 0}
			<EmptyState
				title={data.products.length === 0 ? 'Nothing in the catalog yet' : 'Nothing matches'}
				description={data.products.length === 0
					? 'Add the products and services you sell.'
					: 'Try other words or filters.'}
			>
				{#snippet icon()}<Package size={20} />{/snippet}
			</EmptyState>
		{:else}
			<div class="overflow-x-auto">
				<table class="w-full text-sm" aria-label="Products">
					<thead class="text-left text-fg-muted">
						<tr>
							<th class="py-2 pr-3 font-medium">Name</th>
							<th class="py-2 pr-3 font-medium">SKU</th>
							<th class="py-2 pr-3 font-medium">Kind</th>
							{#if seesCosts}<th class="py-2 pr-3 text-right font-medium">Cost</th>{/if}
							<th class="py-2 pr-3 text-right font-medium">Price</th>
							<th class="py-2 font-medium">Billing</th>
						</tr>
					</thead>
					<tbody class="divide-y divide-border">
						{#each shown as p (p.id)}
							<tr>
								<td class="py-2 pr-3">
									{#if canManage}
										<button
											type="button"
											class="text-left font-medium text-fg hover:underline"
											onclick={() => edit(p)}
										>
											{p.name}
										</button>
									{:else}
										<span class="font-medium text-fg">{p.name}</span>
									{/if}
									{#if !p.active}<Badge tone="neutral">Retired</Badge>{/if}
									<p class="text-xs text-fg-muted">
										{[p.vendorName, p.category, manyOrgs ? orgName.get(p.orgId) : null]
											.filter(Boolean)
											.join(' · ')}
									</p>
									{#if p.unmatchedVendor && !p.vendorId}
										<p class="flex items-center gap-1 text-xs text-warning">
											<TriangleAlert size={12} /> Unmatched vendor: {p.unmatchedVendor}
										</p>
									{/if}
									{#if p.kind === 'bundle' && p.components.length > 0}
										<p class="text-xs text-fg-muted">
											{p.components.map((c) => `${c.quantity} × ${c.name}`).join(', ')}
										</p>
									{/if}
								</td>
								<td class="py-2 pr-3 font-mono text-xs">{p.sku}</td>
								<td class="py-2 pr-3 capitalize">{p.kind}</td>
								{#if seesCosts}
									<td class="py-2 pr-3 text-right tabular-nums">{money(p.cost, p.currency)}</td>
								{/if}
								<td class="py-2 pr-3 text-right tabular-nums">
									{#if p.price}
										{money(p.price, p.currency)}
									{:else if p.componentsPrice}
										<span title="Its components’ prices added up">
											{money(p.componentsPrice, p.currency)}
										</span>
									{:else}—{/if}
									<span class="text-xs text-fg-muted">/ {p.unit}</span>
								</td>
								<td class="py-2">{billingLabel(p.billing)}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}
	</Card>
</div>

<Dialog bind:open title={editing ? `Edit ${editing.name}` : 'New product'}>
	<form
		method="POST"
		action={action('save')}
		class="flex flex-col gap-4"
		use:enhance={done(() => (open = false))}
	>
		{#if editing}<input type="hidden" name="id" value={editing.id} />{/if}
		<input type="hidden" name="orgId" value={orgId} />
		<input type="hidden" name="product" value={productJson} />
		<div class="grid gap-3 sm:grid-cols-2">
			<Field label="Name" for="p-name" error={errors.name}>
				<Input id="p-name" bind:value={name} required maxlength={200} />
			</Field>
			<Field label="SKU" for="p-sku" error={errors.sku}>
				<Input id="p-sku" bind:value={sku} required maxlength={64} />
			</Field>
			<Field label="Kind" for="p-kind" error={errors.kind}>
				<Select id="p-kind" bind:value={kind} options={KINDS} />
			</Field>
			{#if !editing && data.orgs.length > 1}
				<Field label="Organization" for="p-org">
					<Select
						id="p-org"
						bind:value={orgId}
						options={data.orgs.map((o) => ({ value: o.id, label: o.name }))}
					/>
				</Field>
			{/if}
			<Field label="Category" for="p-category" error={errors.category}>
				<Input id="p-category" bind:value={productCategory} maxlength={100} />
			</Field>
			<Field
				label="Vendor"
				for="p-vendor"
				hint="Who you buy it from: reorders and purchases go to them"
				error={errors.vendorId}
			>
				<Select
					id="p-vendor"
					bind:value={vendorId}
					options={vendorOptions}
					disabled={!data.canPickVendor}
				/>
			</Field>
			<Field label="Manufacturer part number" for="p-mpn" error={errors.manufacturerPart}>
				<Input id="p-mpn" bind:value={manufacturerPart} maxlength={100} />
			</Field>
			<Field label="Unit" for="p-unit" hint="each, hour, month, user, device…" error={errors.unit}>
				<Input id="p-unit" bind:value={unit} maxlength={32} />
			</Field>
			<Field label="Cost" for="p-cost" error={errors.cost} class={seesCosts ? '' : 'hidden'}>
				<Input id="p-cost" bind:value={cost} inputmode="decimal" placeholder="0.00" />
			</Field>
			<Field
				label="Price"
				for="p-price"
				hint={kind === 'bundle' ? 'Leave empty to add up its components' : undefined}
				error={errors.price}
			>
				<Input id="p-price" bind:value={price} inputmode="decimal" placeholder="0.00" />
			</Field>
			<Field label="Currency" for="p-currency" error={errors.currency}>
				<CurrencySelect id="p-currency" bind:value={currency} preferred={data.defaultCurrency} />
			</Field>
			<Field label="Billing" for="p-billing" error={errors.billing}>
				<Select id="p-billing" bind:value={billing} options={BILLING} />
			</Field>
		</div>
		{#if unmatchedVendor && !vendorId && !dismissUnmatched}
			<div
				class="flex flex-wrap items-center gap-2 rounded-md border border-warning/40 bg-warning/10 px-3 py-2 text-sm text-fg"
				role="note"
			>
				<TriangleAlert size={16} class="text-warning" />
				<span class="min-w-0 flex-1">
					Unmatched vendor: <strong>{unmatchedVendor}</strong> — pick one under
					<strong>Vendor</strong>. Until then it isn’t reordered or bought automatically.
				</span>
				<Button size="sm" variant="ghost" onclick={() => (dismissUnmatched = true)}>Dismiss</Button>
			</div>
		{/if}
		<Field label="Description" for="p-description" error={errors.description}>
			<textarea
				id="p-description"
				bind:value={description}
				rows="3"
				maxlength="4000"
				class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
			></textarea>
		</Field>

		{#if kind === 'bundle'}
			<fieldset class="flex flex-col gap-2">
				<legend class="mb-1 text-sm font-medium text-fg">In the bundle</legend>
				{#if errors.components}<p class="text-sm text-danger">{errors.components}</p>{/if}
				{#each parts as part, i (i)}
					<div class="flex items-end gap-2" role="group" aria-label="Component {i + 1}">
						<div class="min-w-0 flex-1">
							<Field label="Product" for="part-{i}" error={errors[`components/${i}/productId`]}>
								<Select id="part-{i}" bind:value={part.productId} options={partOptions} />
							</Field>
						</div>
						<div class="w-24">
							<Field label="Quantity" for="qty-{i}" error={errors[`components/${i}/quantity`]}>
								<Input id="qty-{i}" bind:value={part.quantity} inputmode="decimal" />
							</Field>
						</div>
						<button
							type="button"
							class="pb-2 text-fg-subtle hover:text-danger"
							aria-label="Remove component {i + 1}"
							onclick={() => (parts = parts.filter((_, j) => j !== i))}
						>
							<Trash2 size={16} />
						</button>
					</div>
				{/each}
				<div>
					<Button
						size="sm"
						variant="secondary"
						onclick={() => (parts = [...parts, { productId: '', quantity: '1' }])}
					>
						<Plus size={14} /> Add a Product
					</Button>
				</div>
			</fieldset>
		{/if}

		<div class="flex flex-wrap gap-4">
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" bind:checked={taxable} /> Taxable
			</label>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" bind:checked={active} /> Offered (untick to retire it)
			</label>
		</div>
		<div class="flex justify-between gap-2">
			<div>
				{#if editing}
					<Button type="submit" variant="danger" formaction={action('delete')}>Delete</Button>
				{/if}
			</div>
			<div class="flex gap-2">
				<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</div>
	</form>
</Dialog>

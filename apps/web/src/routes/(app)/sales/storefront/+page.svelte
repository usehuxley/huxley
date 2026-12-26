<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ModulePacksBanner from '#lib/packs/ModulePacksBanner.svelte';
	import type { SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { FolderTree, Plus, ShoppingBag, Store } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		CurrencySelect,
		Dialog,
		EmptyState,
		Field,
		Input,
		Select,
		Tabs,
		toast
	} from '@usehuxley/ui';
	import { label, money, oppRef } from '#lib/sales/labels.ts';
	import {
		BILLING,
		REQUEST_STATUSES,
		estimate,
		requestTone,
		SHOW_PRICE
	} from '#lib/sales/storefront.ts';
	import type { components } from '@usehuxley/api-client';
	import type { PageProps } from './$types';

	type Item = components['schemas']['StorefrontItem'];
	type Category = components['schemas']['StorefrontCategory'];
	type Billing = components['schemas']['QuoteBilling'];
	type ShowPrice = components['schemas']['StorefrontShowPrice'];

	let { data, form }: PageProps = $props();
	const initialTab = () => data.tab;
	let tab = $state(initialTab());
	let errors: Record<string, string> = $derived(
		form && 'errors' in form ? (form.errors ?? {}) : {}
	);

	// Categories as a tree: top-level ones, each with its subcategories.
	let tops = $derived(data.categories.filter((c) => !c.parentId));
	let childrenOf = (id: string) => data.categories.filter((c) => c.parentId === id);
	let categoryName = $derived.by(() => {
		const byId = new Map(data.categories.map((c) => [c.id, c]));
		return (id: string | null | undefined) => {
			const c = id ? byId.get(id) : undefined;
			if (!c) return 'No category';
			const parent = c.parentId ? byId.get(c.parentId) : undefined;
			return parent ? `${parent.name} › ${c.name}` : c.name;
		};
	});
	let categoryOptions = $derived([
		{ value: '', label: 'No category' },
		...tops.flatMap((t) => [
			{ value: t.id, label: t.name },
			...childrenOf(t.id).map((c) => ({ value: c.id, label: `${t.name} › ${c.name}` }))
		])
	]);
	let clientName = $derived(new Map(data.clients.map((c) => [c.value, c.label])));

	const done =
		(after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				const saved = (result.data as { saved?: string } | undefined)?.saved ?? 'Saved.';
				toast.push({ title: saved, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failure = result.data as { message?: string } | undefined;
				toast.push({ title: failure?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};

	// ---- the item being added or changed ----
	let itemOpen = $state(false);
	let editing = $state<Item | null>(null);
	let kind = $state<'product' | 'generic'>('generic');
	let productId = $state('');
	let name = $state('');
	let description = $state('');
	let categoryId = $state('');
	let price = $state('');
	let priceMax = $state('');
	let currency = $state('');
	let billing = $state<Billing | ''>('');
	let unit = $state('');
	let showPrice = $state<ShowPrice>('inherit');
	let active = $state(true);
	let limited = $state(false);
	let orgIds = $state<string[]>([]);
	let removeImage = $state(false);

	let productOptions = $derived([
		{ value: '', label: 'Choose a product' },
		...data.products
			.filter((p) => p.active || p.id === productId)
			.map((p) => ({ value: p.id, label: `${p.name} (${p.sku})` }))
	]);

	function editItem(i: Item | null) {
		editing = i;
		kind = i?.product ? 'product' : i ? 'generic' : 'product';
		productId = i?.product?.id ?? '';
		name = i?.name ?? '';
		description = i?.description ?? '';
		categoryId = i?.categoryId ?? '';
		price = i?.price ?? '';
		priceMax = i?.priceMax ?? '';
		currency = i?.currency ?? data.settings.currency;
		billing = i?.billing ?? '';
		unit = i?.unit ?? '';
		showPrice = i?.showPrice ?? 'inherit';
		active = i?.active ?? true;
		orgIds = [...(i?.orgIds ?? [])];
		limited = orgIds.length > 0;
		removeImage = false;
		itemOpen = true;
	}

	let itemJson = $derived(
		JSON.stringify({
			categoryId: categoryId || null,
			productId: kind === 'product' ? productId || null : null,
			name: name.trim() || null,
			description,
			price: price.trim() || null,
			priceMax: priceMax.trim() || null,
			// Its own price's currency (a product's own price keeps the product's).
			currency: price.trim() ? currency : null,
			billing: billing || null,
			unit: unit.trim() || null,
			showPrice,
			active,
			orgIds: limited ? orgIds : [],
			...(editing ? { version: editing.version } : {})
		})
	);

	// ---- the category being added or changed ----
	let categoryOpen = $state(false);
	let editingCategory = $state<Category | null>(null);
	let categoryNameInput = $state('');
	let categoryDescription = $state('');
	let parentId = $state('');
	function editCategory(c: Category | null, parent = '') {
		editingCategory = c;
		categoryNameInput = c?.name ?? '';
		categoryDescription = c?.description ?? '';
		parentId = c?.parentId ?? parent;
		categoryOpen = true;
	}
	let parentOptions = $derived([
		{ value: '', label: 'None (a top-level category)' },
		...tops.filter((t) => t.id !== editingCategory?.id).map((t) => ({ value: t.id, label: t.name }))
	]);

	// ---- settings ----
	const s0 = () => data.settings;
	let showPrices = $state(s0().showPrices);
	let sCurrency = $state(s0().currency);
	let allClients = $state(s0().allClients);
	let clientIds = $state<string[]>(s0().clients.map((c) => c.id));
	let everyoneRequests = $state(s0().everyoneRequests);
	let allowCustom = $state(s0().allowCustom);
	let intro = $state(s0().intro);
	let defaultOwnerId = $state(s0().defaultOwnerId ?? '');
	let approval = $state(s0().approval);
	let approvalThreshold = $state(s0().approvalThreshold ?? '');
	let settingsJson = $derived(
		JSON.stringify({
			showPrices,
			currency: sCurrency,
			allClients,
			clientIds: allClients ? [] : clientIds,
			everyoneRequests,
			allowCustom,
			intro,
			defaultOwnerId: defaultOwnerId || null,
			approval,
			approvalThreshold: approval && String(approvalThreshold).trim() ? approvalThreshold : null,
			version: data.settings.version
		})
	);

	const when = (iso: string) => new Date(iso).toLocaleDateString();
	let tabs = $derived([
		{ value: 'requests', label: `Requests (${data.requests.length})` },
		{ value: 'items', label: `Items (${data.items.length})` },
		{ value: 'categories', label: 'Categories' },
		...(data.canConfigure ? [{ value: 'settings', label: 'Settings' }] : [])
	]);
</script>

<PageTitle title="Storefront · Sales" />

<div class="flex flex-col gap-6">
	<ModulePacksBanner
		module="storefront"
		packs={data.setup.packs}
		canInstall={data.setup.canInstall}
		message={form && 'packMessage' in form ? form.packMessage : null}
	/>
	<header class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Storefront</h1>
			<p class="mt-1 text-sm text-fg-muted">
				What clients can ask you to quote from the portal. Each request opens an opportunity.
			</p>
		</div>
		{#if data.canConfigure}
			<div class="flex gap-2">
				<Button onclick={() => editCategory(null)}><FolderTree size={16} /> New Category</Button>
				<Button variant="primary" onclick={() => editItem(null)}>
					<Plus size={16} /> New Item
				</Button>
			</div>
		{/if}
	</header>

	<Tabs bind:value={tab} items={tabs} label="Storefront sections">
		{#snippet panel(value)}
			{#if value === 'requests'}
				<Card>
					{#if data.requests.length === 0}
						<EmptyState
							title="No requests yet"
							description="When a client asks for a quote from the portal, it shows here."
						>
							{#snippet icon()}<ShoppingBag size={20} />{/snippet}
						</EmptyState>
					{:else}
						<ul class="flex flex-col divide-y divide-border" aria-label="Requests">
							{#each data.requests as r (r.id)}
								{@const est = estimate(r.lines, r.currency)}
								<li class="flex flex-wrap items-start justify-between gap-3 py-3 first:pt-0">
									<div class="min-w-0 flex-1">
										<p class="font-medium text-fg">
											Request {r.number} ·
											<a
												href={resolve('/(app)/clients/[id]', { id: r.orgId })}
												class="hover:underline"
											>
												{r.orgName}
											</a>
										</p>
										<p class="text-xs text-fg-muted">
											{r.requesterName} · {when(r.createdAt)}
											{#if r.opportunityId && r.opportunityNumber}
												·
												<a
													href={resolve('/(app)/sales/opportunities/[id]', {
														id: r.opportunityId
													})}
													class="text-accent hover:underline"
												>
													{oppRef(r.opportunityNumber)}
												</a>
											{/if}
											{#if est}· about {est}{/if}
											{#if r.approvalStatus === 'approved' && r.decidedByName}
												· approved by {r.decidedByName}
											{/if}
											{#if r.cancelledByName}· cancelled by {r.cancelledByName}{/if}
										</p>
										<ul class="mt-1 text-sm text-fg">
											{#each r.lines as l (l.id)}
												<li>
													{l.quantity} × {l.name}{#if l.note}<span class="text-fg-muted">
															— {l.note}
														</span>{/if}
												</li>
											{/each}
											{#if r.customRequest}
												<li><span class="text-fg-muted">Not listed:</span> {r.customRequest}</li>
											{/if}
											{#if r.note}
												<li><span class="text-fg-muted">Note:</span> {r.note}</li>
											{/if}
										</ul>
									</div>
									<div class="flex items-center gap-2">
										<Badge tone={requestTone(r.status)}>{label(REQUEST_STATUSES, r.status)}</Badge>
										{#if data.canWrite && r.status === 'requested'}
											<form method="POST" action="?/quote" use:enhance={done()}>
												<input type="hidden" name="id" value={r.id} />
												<Button type="submit" size="sm">Draft Quote</Button>
											</form>
										{/if}
									</div>
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{:else if value === 'items'}
				<Card>
					{#if data.items.length === 0}
						<EmptyState
							title="Nothing in the storefront yet"
							description="Add catalog products, or generic items with an estimated price."
						>
							{#snippet icon()}<Store size={20} />{/snippet}
						</EmptyState>
					{:else}
						<div class="overflow-x-auto">
							<table class="w-full text-sm" aria-label="Storefront items">
								<thead class="text-left text-fg-muted">
									<tr>
										<th class="py-2 pr-3 font-medium">Item</th>
										<th class="py-2 pr-3 font-medium">Category</th>
										<th class="py-2 pr-3 text-right font-medium">Estimate</th>
										<th class="py-2 font-medium">Shown To</th>
									</tr>
								</thead>
								<tbody class="divide-y divide-border">
									{#each data.items as i (i.id)}
										<tr>
											<td class="py-2 pr-3">
												<div class="flex items-center gap-3">
													{#if i.hasImage && i.imageScan !== 'infected'}
														<img
															src="/sales/storefront/items/{i.id}/image?v={i.version}"
															alt=""
															class="h-9 w-9 rounded object-cover"
														/>
													{/if}
													<div>
														{#if data.canConfigure}
															<button
																type="button"
																class="text-left font-medium text-fg hover:underline"
																onclick={() => editItem(i)}
															>
																{i.display.name}
															</button>
														{:else}
															<span class="font-medium text-fg">{i.display.name}</span>
														{/if}
														{#if !i.active}<Badge tone="neutral">Off</Badge>{/if}
														{#if i.product && !i.product.active}
															<Badge tone="warning">Product retired</Badge>
														{/if}
														<p class="text-xs text-fg-muted">
															{i.product ? `Catalog: ${i.product.sku}` : 'Generic item'}
														</p>
													</div>
												</div>
											</td>
											<td class="py-2 pr-3">{categoryName(i.categoryId)}</td>
											<td class="py-2 pr-3 text-right tabular-nums">
												{#if i.display.price}
													{i.display.priceMax
														? `${money(i.display.price, i.display.currency)} – ${money(i.display.priceMax, i.display.currency)}`
														: money(i.display.price, i.display.currency)}
													<span class="text-xs text-fg-muted">
														/ {i.display.unit} · {label(BILLING, i.display.billing)}
													</span>
													{#if !i.display.priceShown}
														<p class="text-xs text-fg-muted">Hidden from clients</p>
													{/if}
												{:else}
													<span class="text-fg-muted">On request</span>
												{/if}
											</td>
											<td class="py-2">
												{i.orgIds.length === 0
													? 'Every client'
													: i.orgIds.map((o) => clientName.get(o) ?? 'A client').join(', ')}
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}
				</Card>
			{:else if value === 'categories'}
				<Card>
					{#if tops.length === 0}
						<EmptyState
							title="No categories"
							description="Group items into categories and subcategories so clients can browse them."
						>
							{#snippet icon()}<FolderTree size={20} />{/snippet}
						</EmptyState>
					{:else}
						<ul class="flex flex-col gap-3" aria-label="Categories">
							{#each tops as t (t.id)}
								<li>
									<div class="flex items-center justify-between gap-2">
										{#if data.canConfigure}
											<button
												type="button"
												class="font-medium text-fg hover:underline"
												onclick={() => editCategory(t)}
											>
												{t.name}
											</button>
										{:else}
											<span class="font-medium text-fg">{t.name}</span>
										{/if}
										<span class="flex items-center gap-3 text-xs text-fg-muted">
											{t.items} items
											{#if data.canConfigure}
												<button
													type="button"
													class="font-semibold text-accent hover:underline"
													onclick={() => editCategory(null, t.id)}
												>
													Add Subcategory
												</button>
											{/if}
										</span>
									</div>
									{#if childrenOf(t.id).length > 0}
										<ul class="mt-1 ml-5 flex flex-col gap-1 border-l border-border pl-3">
											{#each childrenOf(t.id) as c (c.id)}
												<li class="flex items-center justify-between gap-2 text-sm">
													{#if data.canConfigure}
														<button
															type="button"
															class="text-fg hover:underline"
															onclick={() => editCategory(c)}
														>
															{c.name}
														</button>
													{:else}
														<span class="text-fg">{c.name}</span>
													{/if}
													<span class="text-xs text-fg-muted">{c.items} items</span>
												</li>
											{/each}
										</ul>
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{:else if value === 'settings'}
				<Card>
					<form
						method="POST"
						action="?/saveSettings"
						class="flex max-w-2xl flex-col gap-4"
						use:enhance={done()}
					>
						<input type="hidden" name="settings" value={settingsJson} />
						<fieldset class="flex flex-col gap-2">
							<legend class="mb-1 text-sm font-medium text-fg">Offered To</legend>
							<label class="flex items-center gap-2 text-sm text-fg">
								<input type="radio" bind:group={allClients} value={true} /> Every client
							</label>
							<label class="flex items-center gap-2 text-sm text-fg">
								<input type="radio" bind:group={allClients} value={false} /> Only these clients
							</label>
							{#if !allClients}
								<div
									class="ml-6 grid max-h-48 gap-1 overflow-y-auto sm:grid-cols-2"
									role="group"
									aria-label="Clients offered the storefront"
								>
									{#each data.clients as c (c.value)}
										<label class="flex items-center gap-2 text-sm text-fg">
											<input type="checkbox" bind:group={clientIds} value={c.value} />
											{c.label}
										</label>
									{/each}
								</div>
								{#if errors.clientIds}<p class="text-sm text-danger">{errors.clientIds}</p>{/if}
							{/if}
						</fieldset>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" bind:checked={showPrices} /> Show estimated prices
						</label>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" bind:checked={everyoneRequests} />
							Client users can request (approvers and admins always can)
						</label>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" bind:checked={allowCustom} />
							Clients can ask for something that isn't listed
						</label>
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" bind:checked={approval} />
							Client users' requests need a client approver first
						</label>
						{#if approval}
							<div class="ml-6 max-w-xs">
								<Field
									label="Only from"
									for="sf-threshold"
									hint="First-year estimate (one-time plus 12 months). Leave blank for every request."
									error={errors.approvalThreshold}
								>
									<Input
										id="sf-threshold"
										inputmode="decimal"
										bind:value={approvalThreshold}
										placeholder="Every request"
									/>
								</Field>
							</div>
						{/if}
						<div class="grid gap-3 sm:grid-cols-2">
							<Field
								label="Currency"
								for="sf-currency"
								hint="For generic items and the opportunities made"
								error={errors.currency}
							>
								<CurrencySelect id="sf-currency" bind:value={sCurrency} />
							</Field>
							<Field
								label="Default owner"
								for="sf-owner"
								hint="Owns requests from clients without an account manager"
								error={errors.defaultOwnerId}
							>
								<Select
									id="sf-owner"
									bind:value={defaultOwnerId}
									options={[{ value: '', label: 'Nobody' }, ...data.people]}
								/>
							</Field>
						</div>
						<p class="text-sm text-fg-muted">
							The Storefront pack's workflows tell the opportunity's owner about requests and email
							client approvers. To tell a team about every request too, set the
							<code>storefront_also_tell</code> variable to <code>team:&lt;id&gt;</code>, or change
							the workflow.
						</p>
						<Field
							label="Intro"
							for="sf-intro"
							hint="Shown at the top of the storefront in the portal"
							error={errors.intro}
						>
							<textarea
								id="sf-intro"
								bind:value={intro}
								rows="3"
								maxlength="4000"
								class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
							></textarea>
						</Field>
						<div><Button type="submit" variant="primary">Save</Button></div>
					</form>
				</Card>
			{/if}
		{/snippet}
	</Tabs>
</div>

<Dialog bind:open={itemOpen} title={editing ? `Edit ${editing.display.name}` : 'New Item'}>
	<form
		method="POST"
		action="?/saveItem"
		enctype="multipart/form-data"
		class="flex flex-col gap-4"
		use:enhance={done(() => (itemOpen = false))}
	>
		{#if editing}<input type="hidden" name="id" value={editing.id} />{/if}
		<input type="hidden" name="item" value={itemJson} />
		<fieldset class="flex gap-4">
			<legend class="mb-1 text-sm font-medium text-fg">What It Is</legend>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="radio" bind:group={kind} value="product" /> A catalog product
			</label>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="radio" bind:group={kind} value="generic" /> A generic item
			</label>
		</fieldset>
		<div class="grid gap-3 sm:grid-cols-2">
			{#if kind === 'product'}
				<Field label="Product" for="i-product" error={errors.productId}>
					<Select id="i-product" bind:value={productId} options={productOptions} />
				</Field>
			{/if}
			<Field
				label="Name"
				for="i-name"
				hint={kind === 'product' ? "Leave empty to use the product's" : undefined}
				error={errors.name}
			>
				<Input id="i-name" bind:value={name} maxlength={200} required={kind === 'generic'} />
			</Field>
			<Field label="Category" for="i-category" error={errors.categoryId}>
				<Select id="i-category" bind:value={categoryId} options={categoryOptions} />
			</Field>
			<Field
				label="Estimated price"
				for="i-price"
				hint={kind === 'product' ? "Leave empty to use the product's price" : 'Or the low end'}
				error={errors.price}
			>
				<Input id="i-price" bind:value={price} inputmode="decimal" placeholder="0.00" />
			</Field>
			<Field label="Up to" for="i-price-max" hint="For a price range" error={errors.priceMax}>
				<Input id="i-price-max" bind:value={priceMax} inputmode="decimal" placeholder="0.00" />
			</Field>
			<Field label="Currency" for="i-currency" error={errors.currency}>
				<CurrencySelect id="i-currency" bind:value={currency} preferred={data.settings.currency} />
			</Field>
			<Field label="Billing" for="i-billing" error={errors.billing}>
				<Select
					id="i-billing"
					bind:value={billing}
					options={[
						{ value: '', label: kind === 'product' ? "The product's" : 'One time' },
						...BILLING
					]}
				/>
			</Field>
			<Field label="Unit" for="i-unit" hint="each, hour, user, device…" error={errors.unit}>
				<Input id="i-unit" bind:value={unit} maxlength={32} />
			</Field>
			<Field label="Price shown" for="i-show" error={errors.showPrice}>
				<Select id="i-show" bind:value={showPrice} options={SHOW_PRICE} />
			</Field>
		</div>
		<Field label="Description" for="i-description" error={errors.description}>
			<textarea
				id="i-description"
				bind:value={description}
				rows="3"
				maxlength="4000"
				class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
			></textarea>
		</Field>
		<Field
			label="Image"
			for="i-image"
			hint="PNG, JPEG, WebP or GIF, up to 5 MB"
			error={errors.file}
		>
			<input
				id="i-image"
				name="image"
				type="file"
				accept="image/png,image/jpeg,image/webp,image/gif"
				class="text-sm text-fg"
			/>
		</Field>
		{#if editing?.hasImage && editing.imageScan && editing.imageScan !== 'clean'}
			<p class="text-sm {editing.imageScan === 'infected' ? 'text-danger' : 'text-fg-muted'}">
				{editing.imageScan === 'infected'
					? 'The malware scan quarantined this image: clients never see it.'
					: editing.imageScan === 'failed'
						? "The malware scan couldn't check this image: clients don't see it."
						: 'Waiting for the malware scan: clients see the image once it passes.'}
			</p>
		{/if}
		{#if editing?.hasImage}
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" name="removeImage" bind:checked={removeImage} /> Remove the image
			</label>
		{/if}
		<fieldset class="flex flex-col gap-2">
			<legend class="mb-1 text-sm font-medium text-fg">Shown To</legend>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="radio" bind:group={limited} value={false} /> Every client offered the storefront
			</label>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="radio" bind:group={limited} value={true} /> Only these clients
			</label>
			{#if limited}
				<div
					class="ml-6 grid max-h-40 gap-1 overflow-y-auto sm:grid-cols-2"
					role="group"
					aria-label="Clients who see it"
				>
					{#each data.clients as c (c.value)}
						<label class="flex items-center gap-2 text-sm text-fg">
							<input type="checkbox" bind:group={orgIds} value={c.value} />
							{c.label}
						</label>
					{/each}
				</div>
				{#if errors.orgIds}<p class="text-sm text-danger">{errors.orgIds}</p>{/if}
			{/if}
		</fieldset>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" bind:checked={active} /> Offered (untick to hide it)
		</label>
		<div class="flex justify-between gap-2">
			<div>
				{#if editing}
					<Button type="submit" variant="danger" formaction="?/deleteItem">Delete</Button>
				{/if}
			</div>
			<div class="flex gap-2">
				<Button variant="ghost" onclick={() => (itemOpen = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</div>
	</form>
</Dialog>

<Dialog
	bind:open={categoryOpen}
	title={editingCategory ? `Edit ${editingCategory.name}` : 'New Category'}
>
	<form
		method="POST"
		action="?/saveCategory"
		class="flex flex-col gap-4"
		use:enhance={done(() => (categoryOpen = false))}
	>
		{#if editingCategory}<input type="hidden" name="id" value={editingCategory.id} />{/if}
		<Field label="Name" for="c-name" error={errors.name}>
			<Input id="c-name" name="name" bind:value={categoryNameInput} required maxlength={100} />
		</Field>
		<Field label="Inside" for="c-parent" error={errors.parentId}>
			<Select id="c-parent" name="parentId" bind:value={parentId} options={parentOptions} />
		</Field>
		<Field label="Description" for="c-description" error={errors.description}>
			<textarea
				id="c-description"
				name="description"
				bind:value={categoryDescription}
				rows="2"
				maxlength="2000"
				class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
			></textarea>
		</Field>
		<div class="flex justify-between gap-2">
			<div>
				{#if editingCategory}
					<Button type="submit" variant="danger" formaction="?/deleteCategory">Delete</Button>
				{/if}
			</div>
			<div class="flex gap-2">
				<Button variant="ghost" onclick={() => (categoryOpen = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</div>
	</form>
</Dialog>

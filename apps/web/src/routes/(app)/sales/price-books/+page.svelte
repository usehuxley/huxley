<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import type { SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { BookOpen, Plus, Trash2 } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		EmptyState,
		Field,
		Input,
		Select,
		toast,
		Table,
		Th,
		TableView
	} from '@usehuxley/ui';
	import { money } from '#lib/sales/labels.ts';
	import type { components } from '@usehuxley/api-client';
	import type { PageProps } from './$types';

	type Book = components['schemas']['PriceBook'];

	let { data, form }: PageProps = $props();
	let errors: Record<string, string> = $derived(
		form && 'errors' in form ? (form.errors ?? {}) : {}
	);
	let productById = $derived(new Map(data.products.map((p) => [p.id, p])));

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

	// ---- the book being added or changed ----
	let open = $state(false);
	let editing = $state<Book | null>(null);
	let name = $state('');
	let description = $state('');
	let discountPct = $state('0');
	let active = $state(true);
	let clientIds = $state<string[]>([]);
	let prices = $state<{ productId: string; price: string }[]>([]);
	let adding = $state('');

	function edit(b: Book | null) {
		editing = b;
		name = b?.name ?? '';
		description = b?.description ?? '';
		discountPct = b?.discountPct ?? '0';
		active = b?.active ?? true;
		clientIds = b?.clients.map((c) => c.id) ?? [];
		prices = (b?.prices ?? []).map((p) => ({ productId: p.productId, price: p.price }));
		adding = '';
		open = true;
	}
	function addPrice() {
		const p = productById.get(adding);
		if (!p || prices.some((x) => x.productId === p.id)) return;
		prices.push({ productId: p.id, price: p.price ?? '0' });
		adding = '';
	}
	let productOptions = $derived([
		{ value: '', label: 'Choose a product…' },
		...data.products
			.filter((p) => p.active && !prices.some((x) => x.productId === p.id))
			.map((p) => ({ value: p.id, label: `${p.sku} · ${p.name}` }))
	]);
	let bookJson = $derived(
		JSON.stringify({
			name,
			description,
			discountPct: String(discountPct || '0'),
			active,
			clientIds,
			prices: prices.map((p) => ({ productId: p.productId, price: String(p.price || '0') })),
			version: editing?.version ?? null
		})
	);

	const view = new TableView(() => data.books, {
		name: (b) => b.name,
		discount: (b) => Number(b.discountPct),
		ownPrices: (b) => b.productCount,
		clients: (b) => b.clients.length
	});
</script>

<PageTitle title="Price Books · Sales" />

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Price Books</h1>
			<p class="mt-1 text-sm text-fg-muted">
				Client-specific prices. Quotes and the storefront price a client's products from its book:
				the book's own price, else the list price less its discount.
			</p>
		</div>
		{#if data.canConfigure}
			<Button variant="primary" onclick={() => edit(null)}>
				<Plus size={16} /> New Price Book
			</Button>
		{/if}
	</header>

	<Card>
		{#if data.books.length === 0}
			<EmptyState
				title="No price books yet"
				description="Every client gets list prices until you give it a price book."
			>
				{#snippet icon()}<BookOpen size={20} />{/snippet}
			</EmptyState>
		{:else}
			<Table {view} noun="price books" card={false} aria-label="Price books">
				<thead>
					<tr>
						<Th sort="name">Name</Th>
						<Th sort="discount" align="right">Discount</Th>
						<Th sort="ownPrices" align="right">Own Prices</Th>
						<Th sort="clients">Clients</Th>
					</tr>
				</thead>
				<tbody class="divide-y divide-border">
					{#each view.shown as b (b.id)}
						<tr>
							<td>
								{#if data.canConfigure}
									<button data-row-link type="button" onclick={() => edit(b)}>
										{b.name}
									</button>
								{:else}
									<span class="font-medium text-fg">{b.name}</span>
								{/if}
								{#if !b.active}<Badge tone="neutral">Inactive</Badge>{/if}
								{#if b.description}<p class="text-xs text-fg-muted">{b.description}</p>{/if}
							</td>
							<td class="text-right">
								{Number(b.discountPct) ? `${b.discountPct}%` : '—'}
							</td>
							<td class="text-right">{b.productCount}</td>
							<td class="text-fg-muted">
								{b.clients.length ? b.clients.map((c) => c.name).join(', ') : 'None yet'}
							</td>
						</tr>
					{/each}
				</tbody>
			</Table>
		{/if}
	</Card>
</div>

<Dialog bind:open title={editing ? `Edit ${editing.name}` : 'New Price Book'}>
	<form
		method="POST"
		action="?/save"
		class="flex flex-col gap-4"
		use:enhance={done(() => (open = false))}
	>
		{#if editing}<input type="hidden" name="id" value={editing.id} />{/if}
		<input type="hidden" name="book" value={bookJson} />
		<div class="grid gap-3 sm:grid-cols-[1fr_9rem]">
			<Field label="Name" for="pb-name" error={errors.name}>
				<Input id="pb-name" bind:value={name} maxlength={100} required />
			</Field>
			<Field
				label="Discount (%)"
				for="pb-discount"
				hint="Off other products' list prices"
				error={errors.discountPct}
			>
				<Input id="pb-discount" inputmode="decimal" bind:value={discountPct} />
			</Field>
		</div>
		<Field label="Description" for="pb-description" error={errors.description}>
			<Input id="pb-description" bind:value={description} maxlength={2000} />
		</Field>
		<fieldset class="flex flex-col gap-2">
			<legend class="mb-1 text-sm font-medium text-fg">Own Prices</legend>
			{#if prices.length}
				<ul class="flex flex-col gap-2" aria-label="Own prices">
					{#each prices as p, i (p.productId)}
						{@const product = productById.get(p.productId)}
						<li class="flex items-center gap-2">
							<span class="min-w-0 flex-1 truncate text-sm text-fg">
								{product ? `${product.sku} · ${product.name}` : 'Removed product'}
								{#if product?.price}
									<span class="text-fg-muted">
										(list {money(product.price, product.currency)})
									</span>
								{/if}
							</span>
							<Input
								class="w-28"
								inputmode="decimal"
								aria-label="Price for {product?.name ?? 'the product'}"
								bind:value={p.price}
							/>
							<Button
								size="sm"
								variant="ghost"
								aria-label="Remove {product?.name ?? 'the product'}"
								onclick={() => prices.splice(i, 1)}
							>
								<Trash2 size={14} />
							</Button>
						</li>
					{/each}
				</ul>
			{/if}
			<div class="flex gap-2">
				<Select
					id="pb-add"
					aria-label="Product to price"
					bind:value={adding}
					options={productOptions}
				/>
				<Button onclick={addPrice} disabled={!adding}>Add</Button>
			</div>
			{#if errors.prices}<p class="text-sm text-danger">{errors.prices}</p>{/if}
		</fieldset>
		<fieldset class="flex flex-col gap-2">
			<legend class="mb-1 text-sm font-medium text-fg">Clients</legend>
			<p class="text-xs text-fg-muted">
				A client has one price book; choosing one here moves it from any other. Sub-organizations
				use their parent's unless they have their own.
			</p>
			<div
				class="grid max-h-40 gap-1 overflow-y-auto sm:grid-cols-2"
				role="group"
				aria-label="Clients using it"
			>
				{#each data.clients as c (c.value)}
					<label class="flex items-center gap-2 text-sm text-fg">
						<input type="checkbox" bind:group={clientIds} value={c.value} />
						{c.label}
					</label>
				{/each}
			</div>
			{#if errors.clientIds}<p class="text-sm text-danger">{errors.clientIds}</p>{/if}
		</fieldset>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" bind:checked={active} /> Active (untick to go back to list prices)
		</label>
		<div class="flex justify-between gap-2">
			<div>
				{#if editing}
					<Button type="submit" variant="danger" formaction="?/delete">Delete</Button>
				{/if}
			</div>
			<div class="flex gap-2">
				<Button variant="ghost" onclick={() => (open = false)}>Cancel</Button>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</div>
	</form>
</Dialog>

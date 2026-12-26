<script lang="ts">
	import { resolve } from '$app/paths';
	import { browser } from '$app/env';
	import { enhance } from '#lib/enhance.ts';
	import { ImageOff, Minus, Plus, ShoppingBag, Trash2 } from '@lucide/svelte';
	import { Button, Card, Dialog, EmptyState, Field, Input, SearchBox } from '@usehuxley/ui';
	import { BILLING } from '#lib/quotes/format.ts';
	import { price } from '#lib/storefront/format.ts';
	import type { components } from '@usehuxley/api-client';
	import type { PageProps } from './$types';

	type Item = components['schemas']['PortalStorefrontItem'];

	let { data, form }: PageProps = $props();
	let store = $derived(data.store);
	let tops = $derived(store.categories.filter((c) => !c.parentId));
	let subsOf = (id: string) => store.categories.filter((c) => c.parentId === id);

	// What's shown: a category (with its subcategories) and the words typed.
	let category = $state('');
	let query = $state('');
	let inCategory = $derived.by(() => {
		if (!category) return () => true;
		const ids = new Set([category, ...subsOf(category).map((c) => c.id)]);
		return (i: Item) => !!i.categoryId && ids.has(i.categoryId);
	});
	let shown = $derived(
		store.items.filter((i) => {
			const q = query.trim().toLowerCase();
			if (
				q &&
				!i.name.toLowerCase().includes(q) &&
				!i.description.toLowerCase().includes(q) &&
				!(i.sku ?? '').toLowerCase().includes(q)
			)
				return false;
			return inCategory(i);
		})
	);
	let categoryTitle = $derived(
		store.categories.find((c) => c.id === category)?.name ?? 'Everything'
	);

	// The list being put together, kept in this browser until it's sent.
	type Line = { itemId: string; quantity: number; note: string };
	const key = () => `huxley-storefront:${data.me.accountId}`;
	const restore = (): Line[] => {
		if (!browser) return [];
		try {
			const saved = JSON.parse(localStorage.getItem(key()) ?? '[]') as Line[];
			return saved.filter((l) => store.items.some((i) => i.id === l.itemId));
		} catch {
			return [];
		}
	};
	let lines = $state<Line[]>(restore());
	let customRequest = $state('');
	let note = $state('');
	$effect(() => {
		if (browser) localStorage.setItem(key(), JSON.stringify(lines));
	});
	let byId = $derived(new Map(store.items.map((i) => [i.id, i])));
	const quantityOf = (id: string) => lines.find((l) => l.itemId === id)?.quantity ?? 0;
	function add(id: string) {
		const line = lines.find((l) => l.itemId === id);
		if (line) line.quantity += 1;
		else lines.push({ itemId: id, quantity: 1, note: '' });
	}
	function change(id: string, by: number) {
		const line = lines.find((l) => l.itemId === id);
		if (!line) return;
		line.quantity = Math.max(1, line.quantity + by);
	}
	const remove = (id: string) => (lines = lines.filter((l) => l.itemId !== id));
	let linesJson = $derived(
		JSON.stringify(
			lines.map((l) => ({ itemId: l.itemId, quantity: String(l.quantity), note: l.note }))
		)
	);
	let canSend = $derived(
		store.canRequest && (lines.length > 0 || (store.allowCustom && customRequest.trim() !== ''))
	);
	let sending = $state(false);

	let detail = $state<Item | null>(null);
	let detailOpen = $state(false);
	const open = (i: Item) => {
		detail = i;
		detailOpen = true;
	};
</script>

<svelte:head>
	<title>Storefront · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-6xl flex-col gap-6">
	<div class="flex flex-wrap items-end justify-between gap-3">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Storefront</h1>
			<p class="mt-1 max-w-2xl whitespace-pre-line text-fg-muted">
				{store.intro || 'Choose what you need and we’ll send you a quote.'}
			</p>
		</div>
		<a
			href={resolve('/(portal)/storefront/requests')}
			class="text-sm font-semibold text-accent hover:underline"
		>
			Your Requests
		</a>
	</div>

	<div class="grid gap-6 lg:grid-cols-[12rem_minmax(0,1fr)_20rem]">
		<nav aria-label="Categories" class="flex flex-col gap-1 text-sm">
			<button
				type="button"
				class="rounded-md px-2 py-1 text-left {category === ''
					? 'bg-surface-sunken font-semibold text-fg'
					: 'text-fg-muted hover:text-fg'}"
				aria-current={category === '' ? 'true' : undefined}
				onclick={() => (category = '')}
			>
				Everything
			</button>
			{#each tops as t (t.id)}
				<button
					type="button"
					class="rounded-md px-2 py-1 text-left {category === t.id
						? 'bg-surface-sunken font-semibold text-fg'
						: 'text-fg-muted hover:text-fg'}"
					aria-current={category === t.id ? 'true' : undefined}
					onclick={() => (category = t.id)}
				>
					{t.name}
				</button>
				{#each subsOf(t.id) as c (c.id)}
					<button
						type="button"
						class="ml-3 rounded-md px-2 py-1 text-left {category === c.id
							? 'bg-surface-sunken font-semibold text-fg'
							: 'text-fg-muted hover:text-fg'}"
						aria-current={category === c.id ? 'true' : undefined}
						onclick={() => (category = c.id)}
					>
						{c.name}
					</button>
				{/each}
			{/each}
		</nav>

		<div class="flex min-w-0 flex-col gap-4">
			<div class="flex flex-wrap items-center justify-between gap-3">
				<h2 class="text-lg font-semibold text-fg">{categoryTitle}</h2>
				<SearchBox
					label="Search the storefront"
					placeholder="Search"
					class="w-64"
					bind:value={query}
				/>
			</div>
			{#if shown.length === 0}
				<Card>
					<EmptyState
						title={store.items.length === 0 ? 'Nothing here yet' : 'Nothing matches'}
						description={store.items.length === 0
							? 'Your provider hasn’t added anything yet.'
							: 'Try other words or another category.'}
					>
						{#snippet icon()}<ShoppingBag size={24} />{/snippet}
					</EmptyState>
				</Card>
			{:else}
				<ul class="grid gap-4 sm:grid-cols-2 xl:grid-cols-3" aria-label="Items">
					{#each shown as i (i.id)}
						{@const estimate = price(i, BILLING)}
						<li
							class="flex flex-col overflow-hidden rounded-card border border-border bg-surface shadow-card"
						>
							<button
								type="button"
								class="block aspect-[4/3] w-full bg-surface-sunken"
								onclick={() => open(i)}
								aria-label="About {i.name}"
							>
								{#if i.hasImage}
									<img
										src="/storefront/items/{i.id}/image"
										alt=""
										class="h-full w-full object-cover"
										loading="lazy"
									/>
								{:else}
									<span class="flex h-full items-center justify-center text-fg-subtle">
										<ImageOff size={28} />
									</span>
								{/if}
							</button>
							<div class="flex flex-1 flex-col gap-2 p-4">
								<button
									type="button"
									class="text-left font-semibold text-fg hover:underline"
									onclick={() => open(i)}
								>
									{i.name}
								</button>
								{#if i.description}
									<p class="line-clamp-3 text-sm text-fg-muted">{i.description}</p>
								{/if}
								<p class="mt-auto text-sm text-fg">
									{#if estimate}
										<span class="font-medium">{estimate}</span>
										<span class="text-fg-muted">/ {i.unit}</span>
									{:else}
										<span class="text-fg-muted">Price on request</span>
									{/if}
								</p>
								<Button size="sm" onclick={() => add(i.id)} aria-label="Add {i.name}">
									<Plus size={14} />
									{quantityOf(i.id) > 0 ? `Added (${quantityOf(i.id)})` : 'Add'}
								</Button>
							</div>
						</li>
					{/each}
				</ul>
			{/if}
		</div>

		<Card title="Your Request">
			<form
				method="POST"
				action="?/request"
				class="flex flex-col gap-4"
				use:enhance={() => {
					sending = true;
					return async ({ result, update }) => {
						if (result.type === 'redirect') {
							lines = [];
							if (browser) localStorage.removeItem(key());
						}
						sending = false;
						await update({ reset: false });
					};
				}}
			>
				<input type="hidden" name="lines" value={linesJson} />
				{#if lines.length === 0}
					<p class="text-sm text-fg-muted">Add items, then send them for a quote.</p>
				{:else}
					<ul class="flex flex-col gap-3" aria-label="Your list">
						{#each lines as line (line.itemId)}
							{@const item = byId.get(line.itemId)}
							<li class="flex flex-col gap-2 border-b border-border pb-3 last:border-0">
								<div class="flex items-start justify-between gap-2">
									<span class="text-sm font-medium text-fg">{item?.name}</span>
									<button
										type="button"
										class="text-fg-subtle hover:text-danger"
										aria-label="Remove {item?.name}"
										onclick={() => remove(line.itemId)}
									>
										<Trash2 size={14} />
									</button>
								</div>
								<div class="flex items-center gap-2">
									<button
										type="button"
										class="rounded border border-border p-1 text-fg-muted hover:text-fg"
										aria-label="One fewer {item?.name}"
										onclick={() => change(line.itemId, -1)}
									>
										<Minus size={12} />
									</button>
									<input
										type="number"
										min="1"
										max="100000"
										class="h-8 w-16 rounded-control border border-border-strong bg-surface px-2 text-sm text-fg"
										aria-label="How many {item?.name}"
										bind:value={line.quantity}
									/>
									<button
										type="button"
										class="rounded border border-border p-1 text-fg-muted hover:text-fg"
										aria-label="One more {item?.name}"
										onclick={() => change(line.itemId, 1)}
									>
										<Plus size={12} />
									</button>
									<span class="text-xs text-fg-muted">{item?.unit}</span>
								</div>
								<Input
									placeholder="A note (optional)"
									aria-label="Note for {item?.name}"
									maxlength={1000}
									bind:value={line.note}
								/>
							</li>
						{/each}
					</ul>
				{/if}
				{#if store.allowCustom}
					<Field
						label="Something that isn’t listed"
						for="sf-custom"
						hint="Describe it and we’ll quote it"
					>
						<textarea
							id="sf-custom"
							name="customRequest"
							rows="3"
							maxlength="4000"
							bind:value={customRequest}
							class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
						></textarea>
					</Field>
				{/if}
				<Field label="Anything we should know?" for="sf-note">
					<textarea
						id="sf-note"
						name="note"
						rows="2"
						maxlength="4000"
						bind:value={note}
						class="w-full rounded-md border border-border bg-surface px-3 py-2 text-sm text-fg"
					></textarea>
				</Field>
				{#if form?.message}
					<p class="text-sm text-danger" role="alert">{form.message}</p>
				{/if}
				{#if store.canRequest}
					<Button type="submit" variant="primary" disabled={!canSend || sending}>
						{sending ? 'Sending…' : 'Request a Quote'}
					</Button>
					<p class="text-xs text-fg-muted">
						Prices shown are estimates. We’ll confirm them in a quote.
					</p>
				{:else}
					<p class="text-sm text-fg-muted">Ask an approver at your company to send this request.</p>
				{/if}
			</form>
		</Card>
	</div>
</div>

<Dialog bind:open={detailOpen} title={detail?.name ?? ''}>
	{#if detail}
		{@const estimate = price(detail, BILLING)}
		<div class="flex flex-col gap-4">
			{#if detail.hasImage}
				<img
					src="/storefront/items/{detail.id}/image"
					alt=""
					class="max-h-72 w-full rounded-md object-contain"
				/>
			{/if}
			{#if detail.description}
				<p class="text-sm whitespace-pre-line text-fg">{detail.description}</p>
			{/if}
			<dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
				{#if detail.sku}
					<dt class="text-fg-muted">SKU</dt>
					<dd class="font-mono">{detail.sku}</dd>
				{/if}
				<dt class="text-fg-muted">Estimate</dt>
				<dd>{estimate ? `${estimate} / ${detail.unit}` : 'Price on request'}</dd>
			</dl>
		</div>
	{/if}
	{#snippet footer()}
		<Button onclick={() => (detailOpen = false)}>Close</Button>
		{#if detail}
			<Button
				variant="primary"
				onclick={() => {
					if (detail) add(detail.id);
					detailOpen = false;
				}}
			>
				<Plus size={14} /> Add to Request
			</Button>
		{/if}
	{/snippet}
</Dialog>

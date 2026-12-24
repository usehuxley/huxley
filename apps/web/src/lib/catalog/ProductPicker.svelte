<script lang="ts" generics="T extends PickerProduct">
	// "Add from the catalog…": picks a product to add as a line, on a quote
	// or an agreement. It resets after each pick, so it can add several.
	import { money } from '#lib/sales/labels.ts';
	import type { PickerProduct } from './picker.ts';

	type Product = T;

	// `currency` prices products that don't say theirs.
	let {
		id,
		products,
		onpick,
		currency = 'USD',
		label = 'Add from the catalog'
	}: {
		id: string;
		products: T[];
		onpick: (product: T) => void;
		currency?: string;
		label?: string;
	} = $props();

	// By category (uncategorized last), then by name.
	let groups = $derived.by(() => {
		const by: Record<string, Product[]> = {};
		for (const p of products) (by[p.category ?? ''] ??= []).push(p);
		return Object.entries(by)
			.sort(([a], [b]) => (a === '' ? 1 : b === '' ? -1 : a.localeCompare(b)))
			.map(([category, list]) => ({
				category,
				list: list.toSorted((a, b) => a.name.localeCompare(b.name))
			}));
	});
	const text = (p: Product) =>
		`${p.name} · ${p.sku}${p.price ? ` · ${money(p.price, p.currency ?? currency)}` : ''}`;
</script>

<label for={id} class="sr-only">{label}</label>
<select
	{id}
	class="h-8 max-w-xs rounded-control border border-border-strong bg-surface px-2 text-sm text-fg"
	value=""
	onchange={(e) => {
		const p = products.find((x) => x.id === e.currentTarget.value);
		e.currentTarget.value = '';
		if (p) onpick(p);
	}}
>
	<option value="">{label}…</option>
	{#each groups as g (g.category)}
		{#if groups.length > 1}
			<optgroup label={g.category || 'Other'}>
				{#each g.list as p (p.id)}
					<option value={p.id}>{text(p)}</option>
				{/each}
			</optgroup>
		{:else}
			{#each g.list as p (p.id)}
				<option value={p.id}>{text(p)}</option>
			{/each}
		{/if}
	{/each}
</select>

<script lang="ts">
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { SvelteURLSearchParams } from 'svelte/reactivity';
	import { Boxes, Plus, Printer, Search } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState, Input, Select } from '@usehuxley/ui';
	import { STATUSES, statusLabel, statusTone } from '#lib/assets/form.ts';
	import PrintTagsDialog from '#lib/assets/PrintTagsDialog.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const withParams = (changes: Record<string, string | number | undefined>) => {
		const params = new SvelteURLSearchParams(page.url.search);
		for (const [key, value] of Object.entries(changes)) {
			if (value === undefined || value === '') params.delete(key);
			else params.set(key, String(value));
		}
		const query = params.toString();
		return `${resolve('/(app)/assets')}${query ? `?${query}` : ''}`;
	};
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
</script>

<svelte:head>
	<title>Assets · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold text-fg">Assets</h1>
			<p class="mt-1 text-fg-muted">
				Your clients' devices, tenants, licenses and domains, and how they depend on each other.
			</p>
		</div>
		<div class="flex flex-wrap gap-2">
			<Button
				variant="secondary"
				disabled={pickedAssets.length === 0}
				onclick={() => (printing = true)}
				title={pickedAssets.length === 0 ? 'Pick the assets to print tags for' : undefined}
			>
				<Printer size={16} />
				{pickedAssets.length ? `Print Tags (${pickedAssets.length})` : 'Print Tags'}
			</Button>
			{#if data.canWrite}
				<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- resolved, with ?org= -->
				<Button href={newHref} variant="primary"><Plus size={16} /> New Asset</Button>
			{/if}
		</div>
	</header>

	<form method="GET" class="flex flex-wrap items-end gap-2" role="search">
		<label for="asset-q" class="sr-only">Search assets</label>
		<Input
			id="asset-q"
			name="q"
			value={data.q}
			placeholder="Name, tag, serial, hostname, model"
			class="w-64"
		/>
		<div class="w-44">
			<label for="asset-org-filter" class="sr-only">Organization</label>
			<Select
				id="asset-org-filter"
				name="org"
				value={data.orgId}
				options={[{ value: '', label: 'All organizations' }, ...data.orgs]}
			/>
		</div>
		<div class="w-40">
			<label for="asset-type-filter" class="sr-only">Type</label>
			<Select
				id="asset-type-filter"
				name="type"
				value={data.typeId}
				options={[
					{ value: '', label: 'All types' },
					...data.types.map((t) => ({ value: t.id, label: t.name }))
				]}
			/>
		</div>
		<div class="w-40">
			<label for="asset-status-filter" class="sr-only">Status</label>
			<Select
				id="asset-status-filter"
				name="status"
				value={data.status}
				options={[{ value: '', label: 'In use' }, ...STATUSES]}
			/>
		</div>
		<div class="w-48">
			<label for="asset-warranty-filter" class="sr-only">Warranty</label>
			<Select
				id="asset-warranty-filter"
				name="warranty"
				value={data.warranty}
				options={[
					{ value: '', label: 'Any warranty' },
					{ value: '30', label: 'Warranty ending in 30 days' },
					{ value: '90', label: 'Warranty ending in 90 days' }
				]}
			/>
		</div>
		<Button type="submit"><Search size={16} /> Search</Button>
	</form>

	<Card>
		{#if data.assets.length === 0}
			<EmptyState
				title="No assets match"
				description="Add a client's devices, tenants and licenses, or sync them from an RMM later."
			>
				{#snippet icon()}<Boxes size={20} />{/snippet}
			</EmptyState>
		{:else}
			<table class="w-full text-sm" aria-label="Assets">
				<thead class="text-left text-xs text-fg-muted">
					<tr>
						<th class="w-8 py-2">
							<input
								type="checkbox"
								aria-label="Pick all assets on this page"
								checked={allPicked}
								onchange={(e) =>
									(picked = e.currentTarget.checked ? data.assets.map((a) => a.id) : [])}
							/>
						</th>
						<th class="py-2 font-medium">Name</th>
						<th class="hidden py-2 font-medium sm:table-cell">Tag</th>
						<th class="py-2 font-medium">Type</th>
						<th class="py-2 font-medium">Client</th>
						<th class="py-2 font-medium">Status</th>
						<th class="hidden py-2 font-medium md:table-cell">Serial</th>
						<th class="hidden py-2 font-medium md:table-cell">Used by</th>
						<th class="hidden py-2 font-medium lg:table-cell">Warranty ends</th>
					</tr>
				</thead>
				<tbody class="divide-y divide-border">
					{#each data.assets as a (a.id)}
						<tr>
							<td class="py-2">
								<input
									type="checkbox"
									aria-label="Pick {a.name}"
									checked={picked.includes(a.id)}
									onchange={(e) => pick(a.id, e.currentTarget.checked)}
								/>
							</td>
							<td class="py-2">
								<a
									class="font-medium text-fg hover:underline"
									href={resolve('/(app)/assets/[id]', { id: a.id })}
								>
									{a.name}
								</a>
							</td>
							<td class="hidden py-2 font-mono text-xs text-fg-muted sm:table-cell">
								{a.assetTag}
							</td>
							<td class="py-2 text-fg-muted">{a.typeName}</td>
							<td class="py-2 text-fg-muted">{a.orgName}</td>
							<td class="py-2">
								<Badge tone={statusTone(a.status)}>{statusLabel(a.status)}</Badge>
							</td>
							<td class="hidden py-2 font-mono text-xs text-fg-muted md:table-cell">
								{a.serialNumber}
							</td>
							<td class="hidden py-2 text-fg-muted md:table-cell">{a.contactName ?? ''}</td>
							<td class="hidden py-2 text-fg-muted lg:table-cell">{a.warrantyEndsOn ?? ''}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
	</Card>

	{#if data.pages > 1}
		<div class="flex items-center justify-between text-sm text-fg-muted">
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

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { ArrowLeft } from '@lucide/svelte';
	import { Button, Card, EmptyState, SearchBox } from '@usehuxley/ui';
	import { SitesMap, directionsHref, type Pin } from '@usehuxley/maps';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let query = $state('');

	const address = (s: (typeof data.sites)[number]) =>
		[s.addressLine1, s.city, s.postalCode].filter(Boolean).join(', ');

	let shown = $derived.by(() => {
		const q = query.trim().toLowerCase();
		return q
			? data.sites.filter(
					(s) =>
						s.orgName.toLowerCase().includes(q) ||
						s.name.toLowerCase().includes(q) ||
						(s.city ?? '').toLowerCase().includes(q)
				)
			: data.sites;
	});

	let pins: Pin[] = $derived(
		shown.map((s) => {
			// The client's own directions link, or the one in Settings → Maps.
			const directions = directionsHref(
				{ directionsUrl: s.directionsUrl || data.map.directionsUrl },
				s.latitude,
				s.longitude
			);
			return {
				id: s.id,
				latitude: s.latitude,
				longitude: s.longitude,
				label: `${s.orgName}: ${s.name}`,
				detail: address(s) || null,
				href: `${resolve('/(app)/clients/[id]', { id: s.orgId })}?tab=sites`,
				link: directions ? { href: directions, label: 'Directions' } : null
			};
		})
	);

	let clients = $derived(new Set(shown.map((s) => s.orgId)).size);
</script>

<PageTitle title="Client Map" />

<div class="flex flex-col gap-4">
	<div class="flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Client Map</h1>
			<p class="mt-1 max-w-2xl text-[13.5px] text-fg-subtle">
				Every client site you can see, where it has a place on the map.
			</p>
		</div>
		<Button class="ml-auto" href={resolve('/(app)/clients')}>
			<ArrowLeft size={16} /> Clients
		</Button>
	</div>

	{#if data.sites.length === 0}
		<EmptyState
			title="No sites on the map yet"
			description={data.unlocated > 0
				? `${data.unlocated} ${data.unlocated === 1 ? 'site has' : 'sites have'} no location yet. Sites get one from their address, or set it by hand on the client's Sites tab.`
				: 'Add sites to your clients to see them here.'}
		/>
	{:else}
		<div class="flex flex-wrap items-center gap-3" role="search">
			<SearchBox
				label="Filter the map"
				placeholder="Client, site or city"
				bind:value={query}
				onsubmit={(q: string) => (query = q)}
			/>
			<p class="text-[13px] text-fg-muted" aria-live="polite">
				{shown.length}
				{shown.length === 1 ? 'site' : 'sites'} at {clients}
				{clients === 1 ? 'client' : 'clients'}{#if data.unlocated > 0}
					· {data.unlocated} not on the map yet{/if}{#if data.truncated}
					· showing the first {data.sites.length}{/if}
			</p>
		</div>
		<Card>
			<SitesMap map={data.map} {pins} label="Map of client sites" class="h-[36rem]" />
		</Card>
	{/if}
</div>

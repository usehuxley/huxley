<script lang="ts">
	import { Building2, Navigation } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import { SitesMap, directionsHref, located, type Pin } from '@usehuxley/maps';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	type Site = (typeof data.sites)[number];

	const addressLines = (s: Site) =>
		[
			s.addressLine1,
			s.addressLine2,
			[s.city, s.region, s.postalCode].filter(Boolean).join(', '),
			s.country
		].filter(Boolean);

	const directions = (s: Site) =>
		data.map && located(s) ? directionsHref(data.map, s.latitude!, s.longitude!) : null;

	let pins: Pin[] = $derived(
		data.sites.filter(located).map((s) => {
			const link = directions(s);
			return {
				id: s.id,
				latitude: s.latitude!,
				longitude: s.longitude!,
				label: s.name,
				detail: addressLines(s).slice(0, 2).join(', ') || null,
				link: link ? { href: link, label: 'Directions' } : null
			};
		})
	);
</script>

<svelte:head>
	<title>Sites · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<div>
		<h1 class="text-2xl font-semibold text-fg">Sites</h1>
		<p class="mt-1 text-fg-muted">{data.me.orgName}’s offices and other locations.</p>
	</div>
	{#if data.sites.length === 0}
		<Card>
			<EmptyState title="No sites" description="None are listed for your company yet.">
				{#snippet icon()}<Building2 size={24} />{/snippet}
			</EmptyState>
		</Card>
	{:else}
		{#if data.map && pins.length > 0}
			<Card>
				<SitesMap map={data.map} {pins} label="Map of {data.me.orgName}’s sites" class="h-96" />
			</Card>
		{/if}
		<Card>
			<ul class="flex flex-col divide-y divide-border" aria-label="Sites">
				{#each data.sites as s (s.id)}
					{@const link = directions(s)}
					<li class="flex flex-wrap items-start justify-between gap-3 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="flex items-center gap-2 font-medium text-fg">
								{s.name}
								{#if s.isPrimary}<Badge tone="neutral">Primary</Badge>{/if}
							</p>
							{#each addressLines(s) as line (line)}
								<p class="text-sm text-fg-muted">{line}</p>
							{/each}
							{#if s.phone}<p class="text-sm text-fg-muted">{s.phone}</p>{/if}
						</div>
						{#if link}
							<Button
								size="sm"
								href={link}
								target="_blank"
								rel="noopener noreferrer"
								aria-label="Directions to {s.name}"
							>
								<Navigation size={14} /> Directions
							</Button>
						{/if}
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

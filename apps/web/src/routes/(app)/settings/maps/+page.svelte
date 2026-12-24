<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Button, Card, Field, Input, Switch, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let s = $derived(data.settings);
	const errors = $derived(
		(form && 'errors' in form ? (form.errors as Record<string, string>) : undefined) ?? {}
	);

	const OSM = {
		tileUrl: 'https://tile.openstreetmap.org/{z}/{x}/{y}.png',
		attribution: '© OpenStreetMap contributors',
		attributionUrl: 'https://www.openstreetmap.org/copyright',
		geocoderUrl: 'https://nominatim.openstreetmap.org/search'
	};
	const GOOGLE_DIRECTIONS = 'https://www.google.com/maps/dir/?api=1&destination={lat},{lon}';

	const said: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (back as { message?: string } | undefined)?.message;
			toast.push({
				title: message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
	let unlocated = $derived(s.sites.notFound + s.sites.failed);
</script>

<PageTitle title="Maps · Settings" />

<div class="flex flex-col gap-6">
	<form method="POST" action="?/save" class="flex flex-col gap-6" use:enhance={said}>
		<Card
			title="Maps"
			description="Client pages show a map of the primary office, and each site has a map. Maps are drawn in people's browsers from a tile server."
		>
			<div class="flex max-w-2xl flex-col gap-4">
				<label class="flex items-center gap-3 text-sm text-fg">
					<Switch name="enabled" checked={s.enabled} />
					Show maps
				</label>
				<Field
					label="Tile server URL"
					for="tile-url"
					hint="An XYZ raster tile URL with {'{z}'}, {'{x}'} and {'{y}'}; {'{s}'} for a subdomain and {'{r}'} for high-density screens are optional."
					error={errors.tileUrl}
				>
					<Input id="tile-url" name="tileUrl" value={s.tileUrl} required maxlength={500} />
				</Field>
				<Field
					label="Subdomains"
					for="tile-subdomains"
					hint="The letters {'{s}'} stands for, e.g. abc"
					error={errors.tileSubdomains}
				>
					<Input
						id="tile-subdomains"
						name="tileSubdomains"
						value={s.tileSubdomains}
						maxlength={10}
						class="max-w-40"
					/>
				</Field>
				<div class="grid gap-4 sm:grid-cols-2">
					<Field
						label="Attribution"
						for="attribution"
						hint="Shown on every map, as the tile provider requires"
						error={errors.attribution}
					>
						<Input
							id="attribution"
							name="attribution"
							value={s.attribution}
							required
							maxlength={200}
						/>
					</Field>
					<Field label="Attribution link" for="attribution-url" error={errors.attributionUrl}>
						<Input
							id="attribution-url"
							name="attributionUrl"
							type="url"
							value={s.attributionUrl ?? ''}
							maxlength={500}
						/>
					</Field>
				</div>
				<p class="text-sm text-fg-muted">
					Browsers load tiles straight from this server, so it sees their address and which areas
					are viewed. The default is OpenStreetMap's, which is free for light use under its <a
						class="text-accent hover:underline"
						href="https://operations.osmfoundation.org/policies/tiles/"
						target="_blank"
						rel="noopener noreferrer"
					>
						tile usage policy
					</a>. For heavy use, point this at your own tile server or a commercial one.
				</p>
			</div>
		</Card>

		<Card
			title="Address Lookup"
			description="Huxley finds where a site is from its address after it's saved, and keeps the answer. People can always set a location by hand."
		>
			<div class="flex max-w-2xl flex-col gap-4">
				<label class="flex items-center gap-3 text-sm text-fg">
					<Switch name="geocodingEnabled" checked={s.geocodingEnabled} />
					Look up site addresses
				</label>
				<Field
					label="Geocoder URL"
					for="geocoder-url"
					hint="A Nominatim-compatible search endpoint. It may carry a query string, such as a key."
					error={errors.geocoderUrl}
				>
					<Input
						id="geocoder-url"
						name="geocoderUrl"
						value={s.geocoderUrl}
						required
						maxlength={500}
					/>
				</Field>
				<p class="text-sm text-fg-muted">
					Site addresses are sent to this geocoder, one a second at most. The default is
					OpenStreetMap's Nominatim, under its <a
						class="text-accent hover:underline"
						href="https://operations.osmfoundation.org/policies/nominatim/"
						target="_blank"
						rel="noopener noreferrer"
					>
						usage policy
					</a>. Turn lookup off to keep addresses inside Huxley.
				</p>
			</div>
		</Card>

		<Card
			title="Directions"
			description="Each site with a location gets a Directions link, in the staff app and the client portal."
		>
			<div class="flex max-w-2xl flex-col gap-4">
				<Field
					label="Directions link"
					for="directions-url"
					hint={'A URL with {lat} and {lon}, which become the site’s latitude and longitude. Leave it empty for no link.'}
					error={errors.directionsUrl}
				>
					<Input
						id="directions-url"
						name="directionsUrl"
						value={s.directionsUrl ?? ''}
						maxlength={500}
					/>
				</Field>
				<p class="text-sm text-fg-muted">
					The default opens OpenStreetMap's directions. For Google Maps, use
					<code>{GOOGLE_DIRECTIONS}</code>.
				</p>
			</div>
		</Card>

		<div class="flex flex-wrap gap-2">
			<Button type="submit" variant="primary">Save Map Settings</Button>
		</div>
	</form>

	<Card title="Site Locations">
		<div class="flex flex-wrap items-center justify-between gap-3 text-sm">
			<dl
				class="grid grid-cols-[auto_auto] gap-x-6 gap-y-1 text-fg-muted"
				aria-label="Site locations"
			>
				<dt>Found from the address</dt>
				<dd class="font-medium text-fg">{s.sites.found}</dd>
				<dt>Set by hand</dt>
				<dd class="font-medium text-fg">{s.sites.manual}</dd>
				<dt>Waiting to be looked up</dt>
				<dd class="font-medium text-fg">{s.sites.pending}</dd>
				<dt>Address not found</dt>
				<dd class="font-medium text-fg">{s.sites.notFound}</dd>
				<dt>Lookup failed</dt>
				<dd class="font-medium text-fg">{s.sites.failed}</dd>
			</dl>
			{#if unlocated > 0 && s.enabled && s.geocodingEnabled}
				<form method="POST" action="?/relocate" use:enhance={said}>
					<Button type="submit">Look Up Again</Button>
				</form>
			{/if}
		</div>
	</Card>

	<p class="text-sm text-fg-muted">
		The OpenStreetMap defaults: tiles <code>{OSM.tileUrl}</code>, attribution
		<code>{OSM.attribution}</code> linking to <code>{OSM.attributionUrl}</code>, geocoder
		<code>{OSM.geocoderUrl}</code>.
	</p>
</div>

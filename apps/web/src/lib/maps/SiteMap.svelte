<!-- A map with one site's pin (sc-259), drawn with Leaflet from the tile
     server set in Settings → Maps. With `pick`, clicking the map (or
     dragging the pin) sets the location. Leaflet only loads in the browser. -->
<script lang="ts">
	import 'leaflet/dist/leaflet.css';
	import type { Map as LeafletMap, Marker } from 'leaflet';
	import { onMount } from 'svelte';
	import type { MapView } from './map.ts';

	type Props = {
		map: MapView;
		latitude?: number | null;
		longitude?: number | null;
		/** Who the pin is, for screen readers and its tooltip. */
		label: string;
		/** Click or drag to set the location. */
		pick?: boolean;
		class?: string;
	};

	let {
		map,
		latitude = $bindable(null),
		longitude = $bindable(null),
		label,
		pick = false,
		class: className = 'h-72'
	}: Props = $props();

	let container: HTMLDivElement | undefined = $state();
	let view: LeafletMap | null = null;
	let pin: Marker | null = null;
	let leaflet: typeof import('leaflet') | null = null;

	const has = (lat: number | null | undefined, lng: number | null | undefined) =>
		typeof lat === 'number' && typeof lng === 'number';

	/** The attribution as Leaflet's HTML, from plain text and a link. */
	function attributionHtml() {
		const escape = (s: string) =>
			s.replace(
				/[&<>"']/g,
				(c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!
			);
		const text = escape(map.attribution);
		const url = map.attributionUrl;
		return url && /^https?:\/\//i.test(url)
			? `<a href="${escape(url)}" target="_blank" rel="noopener noreferrer">${text}</a>`
			: text;
	}

	function placePin(L: typeof import('leaflet'), lat: number, lng: number) {
		if (!view) return;
		if (pin) {
			pin.setLatLng([lat, lng]);
			return;
		}
		pin = L.marker([lat, lng], {
			icon: L.divIcon({
				className: 'hx-map-pin',
				html: '<svg viewBox="0 0 24 24" width="32" height="32" aria-hidden="true"><path d="M12 2a7 7 0 0 0-7 7c0 5.25 7 13 7 13s7-7.75 7-13a7 7 0 0 0-7-7Z"/><circle cx="12" cy="9" r="2.6"/></svg>',
				iconSize: [32, 32],
				iconAnchor: [16, 30]
			}),
			title: label,
			alt: label,
			keyboard: true,
			draggable: pick
		}).addTo(view);
		if (pick) {
			pin.on('dragend', () => {
				const at = pin!.getLatLng();
				latitude = round(at.lat);
				longitude = round(at.lng);
			});
		}
	}

	/** Six decimals: about 10 cm. */
	const round = (n: number) => Math.round(n * 1e6) / 1e6;

	onMount(() => {
		let resize: ResizeObserver | null = null;
		let gone = false;
		void import('leaflet').then((module) => {
			if (gone || !container) return;
			const L = (module as unknown as { default?: typeof import('leaflet') }).default ?? module;
			leaflet = L;
			const located = has(latitude, longitude);
			view = L.map(container, {
				center: located ? [latitude!, longitude!] : [20, 0],
				zoom: located ? 16 : 2,
				attributionControl: false,
				scrollWheelZoom: pick
			});
			L.control.attribution({ prefix: false }).addAttribution(attributionHtml()).addTo(view);
			L.tileLayer(map.tileUrl, {
				subdomains: map.tileSubdomains || 'abc',
				maxZoom: 19,
				detectRetina: false,
				referrerPolicy: 'strict-origin-when-cross-origin'
			}).addTo(view);
			if (located) placePin(L, latitude!, longitude!);
			if (pick) {
				view.on('click', (e) => {
					latitude = round(e.latlng.lat);
					longitude = round(e.latlng.lng);
				});
			}
			// In a dialog the map's box settles after it opens.
			resize = new ResizeObserver(() => view?.invalidateSize());
			resize.observe(container);
		});
		return () => {
			gone = true;
			resize?.disconnect();
			view?.remove();
			view = null;
			pin = null;
		};
	});

	// Typed or picked coordinates move the pin.
	$effect(() => {
		const lat = latitude;
		const lng = longitude;
		if (!leaflet || !view) return;
		if (has(lat, lng)) {
			placePin(leaflet, lat!, lng!);
			if (!view.getBounds().contains([lat!, lng!])) view.setView([lat!, lng!], 16);
		} else if (pin) {
			pin.remove();
			pin = null;
		}
	});
</script>

<div
	bind:this={container}
	class="hx-map z-0 w-full overflow-hidden rounded-card border border-border {className}"
	role="region"
	aria-label={pick ? `Map: click to set where ${label} is` : `Map of ${label}`}
></div>

<style>
	.hx-map :global(.hx-map-pin) {
		background: none;
		border: 0;
	}
	.hx-map :global(.hx-map-pin svg) {
		fill: var(--hx-accent, #2f6db3);
		stroke: white;
		stroke-width: 1.2;
		filter: drop-shadow(0 1px 1px rgb(0 0 0 / 0.35));
	}
	.hx-map :global(.hx-map-pin circle) {
		fill: white;
		stroke: none;
	}
	.hx-map :global(.leaflet-container) {
		font: inherit;
	}
</style>

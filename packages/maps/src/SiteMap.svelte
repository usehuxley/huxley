<!-- A map with one site's pin (sc-259), drawn with Leaflet from the tile
     server set in Settings → Maps. With `pick`, clicking the map (or
     dragging the pin) sets the location. Leaflet only loads in the browser. -->
<script lang="ts">
	import 'leaflet/dist/leaflet.css';
	import './maps.css';
	import type { Map as LeafletMap, Marker } from 'leaflet';
	import { onMount } from 'svelte';
	import { addTiles, loadLeaflet, pinIcon, type Leaflet, type MapView } from './map.ts';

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
	let leaflet: Leaflet | null = null;

	const has = (lat: number | null | undefined, lng: number | null | undefined) =>
		typeof lat === 'number' && typeof lng === 'number';

	function placePin(L: Leaflet, lat: number, lng: number) {
		if (!view) return;
		if (pin) {
			pin.setLatLng([lat, lng]);
			return;
		}
		pin = L.marker([lat, lng], {
			icon: pinIcon(L),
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
		void loadLeaflet().then((L) => {
			if (gone || !container) return;
			leaflet = L;
			const located = has(latitude, longitude);
			view = L.map(container, {
				center: located ? [latitude!, longitude!] : [20, 0],
				zoom: located ? 16 : 2,
				attributionControl: false,
				scrollWheelZoom: pick
			});
			addTiles(L, view, map);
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

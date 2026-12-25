<!-- Many sites on one map (sc-295): every client's sites, or a portal
     company's. Each pin's popup names the site and links to it (or to
     directions). Pins close together are clustered (sc-308): a cluster
     shows how many, and clicking it zooms in (or spreads them out where it
     can't). The map fits all the pins. Leaflet only loads in the browser. -->
<script lang="ts">
	import 'leaflet/dist/leaflet.css';
	import './maps.css';
	import type { Map as LeafletMap, Layer } from 'leaflet';
	import { onMount } from 'svelte';
	import {
		addTiles,
		clusterIcon,
		loadLeaflet,
		pinIcon,
		type Leaflet,
		type MapView,
		type Pin
	} from './map.ts';

	type Props = {
		map: MapView;
		pins: Pin[];
		/** What the map shows, for screen readers. */
		label: string;
		class?: string;
	};

	let { map, pins, label, class: className = 'h-[32rem]' }: Props = $props();

	let container: HTMLDivElement | undefined = $state();
	let view: LeafletMap | null = null;
	let layer: Layer | null = null;
	let leaflet: Leaflet | null = null;
	let Clusters: typeof import('leaflet.markercluster').MarkerClusterGroup | null = null;

	/** The popup's content, built as elements (no HTML from data). */
	function popup(pin: Pin): HTMLElement {
		const box = document.createElement('div');
		box.className = 'hx-map-popup';
		const heading = document.createElement(pin.href ? 'a' : 'strong');
		heading.textContent = pin.label;
		if (pin.href && heading instanceof HTMLAnchorElement) heading.href = pin.href;
		box.append(heading);
		if (pin.detail) {
			const detail = document.createElement('div');
			detail.textContent = pin.detail;
			box.append(detail);
		}
		if (pin.link) {
			const link = document.createElement('a');
			link.href = pin.link.href;
			link.textContent = pin.link.label;
			link.target = '_blank';
			link.rel = 'noopener noreferrer';
			box.append(link);
		}
		return box;
	}

	function draw(L: Leaflet, list: Pin[]) {
		if (!view || !Clusters) return;
		layer?.remove();
		const icon = pinIcon(L);
		const group = new Clusters({
			chunkedLoading: true,
			showCoverageOnHover: false,
			maxClusterRadius: 48,
			clusterLabel: (cluster) => `${cluster.getChildCount()} sites`,
			iconCreateFunction: (cluster) => clusterIcon(L, cluster.getChildCount())
		});
		group.addLayers(
			list.map((pin) =>
				L.marker([pin.latitude, pin.longitude], {
					icon,
					title: pin.label,
					alt: pin.label,
					keyboard: true
				}).bindPopup(() => popup(pin))
			)
		);
		// Its types are Leaflet 2's; at run time it's a Leaflet 1.9 layer.
		layer = group as unknown as Layer;
		view.addLayer(layer);
		if (list.length === 1) {
			view.setView([list[0].latitude, list[0].longitude], 15);
		} else if (list.length > 1) {
			view.fitBounds(
				L.latLngBounds(list.map((p) => [p.latitude, p.longitude] as [number, number])),
				{ padding: [32, 32], maxZoom: 15 }
			);
		}
	}

	onMount(() => {
		let resize: ResizeObserver | null = null;
		let gone = false;
		void Promise.all([loadLeaflet(), import('leaflet.markercluster')]).then(([L, clusters]) => {
			if (gone || !container) return;
			leaflet = L;
			Clusters = clusters.MarkerClusterGroup;
			view = L.map(container, {
				center: [20, 0],
				zoom: 2,
				attributionControl: false,
				scrollWheelZoom: false
			});
			addTiles(L, view, map);
			draw(L, pins);
			resize = new ResizeObserver(() => view?.invalidateSize());
			resize.observe(container);
		});
		return () => {
			gone = true;
			resize?.disconnect();
			view?.remove();
			view = null;
			layer = null;
		};
	});

	// New pins (a filter, a reload) redraw the map.
	$effect(() => {
		const list = pins;
		if (leaflet && view) draw(leaflet, list);
	});
</script>

<div
	bind:this={container}
	class="hx-map z-0 w-full overflow-hidden rounded-card border border-border {className}"
	role="region"
	aria-label={label}
	data-pins={pins.length}
></div>

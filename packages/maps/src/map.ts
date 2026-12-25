// Shared by the staff app and the portal (sc-259, sc-295).
import type { Map as LeafletMap } from 'leaflet';

/** How maps are drawn (Settings → Maps): the API's `MapView`. */
export type MapView = {
	enabled: boolean;
	tileUrl: string;
	tileSubdomains: string;
	attribution: string;
	attributionUrl?: string | null;
	geocoding: boolean;
	/** A directions link with `{lat}` and `{lon}`; none when empty. */
	directionsUrl?: string | null;
};

export type Leaflet = typeof import('leaflet');

/** Leaflet, loaded in the browser only. */
export async function loadLeaflet(): Promise<Leaflet> {
	const module = await import('leaflet');
	return (module as unknown as { default?: Leaflet }).default ?? module;
}

const escape = (s: string) =>
	s.replace(
		/[&<>"']/g,
		(c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!
	);

/** The attribution as Leaflet's HTML, from plain text and a link. */
export function attributionHtml(map: MapView): string {
	const text = escape(map.attribution);
	const url = map.attributionUrl;
	return url && /^https?:\/\//i.test(url)
		? `<a href="${escape(url)}" target="_blank" rel="noopener noreferrer">${text}</a>`
		: text;
}

/** Adds the attribution and the tile layer to a new map. */
export function addTiles(L: Leaflet, view: LeafletMap, map: MapView) {
	L.control.attribution({ prefix: false }).addAttribution(attributionHtml(map)).addTo(view);
	L.tileLayer(map.tileUrl, {
		subdomains: map.tileSubdomains || 'abc',
		maxZoom: 19,
		detectRetina: false,
		referrerPolicy: 'strict-origin-when-cross-origin'
	}).addTo(view);
}

/** The pin every map uses. */
export function pinIcon(L: Leaflet) {
	return L.divIcon({
		className: 'hx-map-pin',
		html: '<svg viewBox="0 0 24 24" width="32" height="32" aria-hidden="true"><path d="M12 2a7 7 0 0 0-7 7c0 5.25 7 13 7 13s7-7.75 7-13a7 7 0 0 0-7-7Z"/><circle cx="12" cy="9" r="2.6"/></svg>',
		iconSize: [32, 32],
		iconAnchor: [16, 30],
		popupAnchor: [0, -28]
	});
}

/** A cluster of `count` pins (sc-308): a disc with the number, bigger for more. */
export function clusterIcon(L: Leaflet, count: number) {
	const size = count < 10 ? 34 : count < 100 ? 40 : count < 1000 ? 46 : 52;
	return L.divIcon({
		className: 'hx-map-cluster',
		html: `<span>${count < 10000 ? count : `${Math.floor(count / 1000)}k`}</span>`,
		iconSize: [size, size]
	});
}

/** A pin on a map of many sites. */
export type Pin = {
	id: string;
	latitude: number;
	longitude: number;
	/** The pin's tooltip and the popup's heading. */
	label: string;
	/** A line under it, such as the client or the address. */
	detail?: string | null;
	/** Where the heading links to. */
	href?: string | null;
	/** A second link, such as directions (opens in a new tab). */
	link?: { href: string; label: string } | null;
};

type Located = { latitude?: number | null; longitude?: number | null };

/** Whether the site has a place on the map. */
export function located(site: Located): boolean {
	return typeof site.latitude === 'number' && typeof site.longitude === 'number';
}

/**
 * The directions link for a place, from the Settings → Maps template
 * (`{lat}`, `{lon}`); `null` without one, or for anything but http(s).
 */
export function directionsHref(
	map: Pick<MapView, 'directionsUrl'>,
	latitude: number,
	longitude: number
): string | null {
	const template = map.directionsUrl?.trim();
	if (!template || !Number.isFinite(latitude) || !Number.isFinite(longitude)) return null;
	const href = template
		.replaceAll('{lat}', latitude.toFixed(6))
		.replaceAll('{lon}', longitude.toFixed(6));
	return /^https?:\/\//i.test(href) ? href : null;
}

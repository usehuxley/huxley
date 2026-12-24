import type { components } from '@usehuxley/api-client';

/** How maps are drawn (Settings → Maps). */
export type MapView = components['schemas']['MapView'];

type Located = {
	latitude?: number | null;
	longitude?: number | null;
	locationSource: components['schemas']['LocationSource'];
	geocodeStatus?: string | null;
};

/** Whether the site has a place on the map. */
export function located(site: Located): boolean {
	return typeof site.latitude === 'number' && typeof site.longitude === 'number';
}

/** Why a site has no pin yet, in a few words (`null` when it has one). */
export function locationNote(site: Located, map: MapView): string | null {
	if (located(site)) return null;
	if (site.locationSource === 'address' && map.geocoding) {
		switch (site.geocodeStatus) {
			case 'pending':
				return 'Finding this address on the map…';
			case 'not_found':
				return 'This address wasn’t found on the map. Set the location by hand in Edit.';
			case 'failed':
				return 'Looking this address up failed. Set the location by hand in Edit.';
		}
		return 'Add an address, or set the location by hand in Edit.';
	}
	return 'No location yet. Set it by hand in Edit.';
}

import type { components } from '@usehuxley/api-client';
import { located } from '@usehuxley/maps';

/** How maps are drawn (Settings → Maps). */
export type MapView = components['schemas']['MapView'];

export { located };

type Located = {
	latitude?: number | null;
	longitude?: number | null;
	locationSource: components['schemas']['LocationSource'];
	geocodeStatus?: string | null;
};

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

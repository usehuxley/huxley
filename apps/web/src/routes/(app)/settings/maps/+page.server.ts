import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { forgetMapTileOrigin } from '#lib/server/map-tiles.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/v1/maps/settings');
	if (response.status === 403) error(403, 'You can’t set up maps.');
	if (!data) error(503, 'Could not load the map settings.');
	return { settings: data };
};

/** Field errors by name, from the API's pointers (`/tileUrl` → `tileUrl`). */
function fieldErrors(problem: unknown): Record<string, string> {
	const errors: Record<string, string> = {};
	const list = (problem as { errors?: { pointer: string; message: string }[] } | undefined)?.errors;
	for (const e of list ?? []) errors[e.pointer.replace(/^\//, '')] = e.message;
	return errors;
}

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/maps/settings', {
			body: {
				enabled: form.get('enabled') === 'on',
				tileUrl: formString(form, 'tileUrl'),
				tileSubdomains: formString(form, 'tileSubdomains'),
				attribution: formString(form, 'attribution'),
				attributionUrl: formString(form, 'attributionUrl') || null,
				geocodingEnabled: form.get('geocodingEnabled') === 'on',
				geocoderUrl: formString(form, 'geocoderUrl'),
				directionsUrl: formString(form, 'directionsUrl') || null
			}
		});
		if (!data) {
			return fail(response.status, {
				errors: fieldErrors(problem),
				message: problemMessage(problem, 'Could not save the map settings.')
			});
		}
		// The staff app's Content Security Policy follows the tile server.
		forgetMapTileOrigin();
		return { message: 'Map settings saved.' };
	},
	relocate: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/maps/settings/relocate');
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not queue the lookups.')
			});
		}
		return { message: 'Those sites will be looked up again.' };
	}
};

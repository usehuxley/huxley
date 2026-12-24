import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

/** Every client's sites on one map (sc-295): those you can read. */
export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [view, found] = await Promise.all([
		client.GET('/api/v1/maps'),
		client.GET('/api/v1/companies/sites')
	]);
	if (found.response.status === 404 || view.response.status === 404) {
		error(404, 'Clients and contacts are turned off.');
	}
	if (found.response.status === 403) error(403, 'You can’t see any clients.');
	if (!view.data || !found.data) error(503, 'Could not load the map.');
	if (!view.data.enabled) error(404, 'Maps are turned off.');
	return { map: view.data, ...found.data };
};

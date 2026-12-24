import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

/** The company's sites, on a map when maps are on (sc-295). */
export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/portal/v1/sites');
	if (!data) error(response.status === 403 ? 404 : 503, 'Sites aren’t available.');
	return { sites: data.sites, map: data.map ?? null };
};

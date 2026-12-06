import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/api/portal/v1/agents');
	if (!data) error(response.status === 503 ? 503 : 404, 'The Huxley agent isn’t available.');
	return { agents: data };
};

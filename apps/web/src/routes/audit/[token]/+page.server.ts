import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

/** A compliance program opened through an auditor's link: no sign-in. */
export const load: PageServerLoad = async (event) => {
	const { data, response } = await api(event).GET('/public/audit/{token}', {
		params: { path: { token: event.params.token } }
	});
	if (response.status === 429) error(429, 'Too many requests. Wait a minute and try again.');
	if (!data) error(404, 'This link doesn’t work. It may have expired or been turned off.');
	return { view: data, token: event.params.token };
};

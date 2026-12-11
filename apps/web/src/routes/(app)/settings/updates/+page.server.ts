import { fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { data } = await api(event).GET('/api/v1/platform/updates');
	return { updates: data ?? null };
};

export const actions: Actions = {
	check: async (event) => {
		const { data, error, response } = await api(event).POST('/api/v1/platform/updates/check');
		if (!data)
			return fail(response.status, { message: problemMessage(error, 'The check failed.') });
		if (data.lastError) return fail(502, { message: `The check failed: ${data.lastError}` });
		return {
			message: data.newer
				? `Huxley ${data.latest} is available.`
				: "You're running the latest version."
		};
	}
};

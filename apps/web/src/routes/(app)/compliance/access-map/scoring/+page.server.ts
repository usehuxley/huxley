import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

/** The access map's scoring weights (ADR-160): kept by those with grc:manage. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	const { data, response } = await api(event).GET('/api/v1/grc/access-map/scoring');
	if (response.status === 404) error(404, 'Compliance is turned off.');
	if (!data) error(response.status === 403 ? 403 : 503, 'Could not load the scoring weights.');
	return { scoring: data, canManage };
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const weights: Record<string, number> = {};
		for (const [k, v] of form.entries()) {
			if (!k.startsWith('w.') || typeof v !== 'string' || v.trim() === '') continue;
			weights[k.slice(2)] = Number(v);
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/grc/access-map/scoring', { body: { weights } });
		if (!data) return failed(response.status, problem, 'Could not save them.');
		return { message: 'Saved. Every map is scored with these now.' };
	},
	reset: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/grc/access-map/scoring', {
			body: { weights: {} }
		});
		if (!data) return failed(response.status, problem, 'Could not reset them.');
		return { message: 'Back to the defaults.' };
	}
};

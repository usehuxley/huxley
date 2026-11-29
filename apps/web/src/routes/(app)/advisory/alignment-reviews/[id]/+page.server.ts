import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed } from '#lib/compliance/server.ts';
import { advisoryAccess } from '#lib/advisory/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type AlignmentStatus = components['schemas']['AlignmentStatus'];
const STATUSES: AlignmentStatus[] = ['aligned', 'misaligned', 'not_applicable', 'not_reviewed'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const access = advisoryAccess(user);
	const { data, response } = await api(event).GET('/api/v1/advisory/alignment-reviews/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data) error(response.status === 404 ? 404 : 503, 'No such review.');
	return { review: data, ...access };
};

export const actions: Actions = {
	answer: async (event) => {
		const form = await event.request.formData();
		const s = formString(form, 'status');
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/advisory/alignment-reviews/{id}/items/{standard_id}',
			{
				params: { path: { id: event.params.id, standard_id: formString(form, 'standardId') } },
				body: {
					status: STATUSES.find((x) => x === s) ?? 'not_reviewed',
					notes: formString(form, 'notes') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	complete: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/advisory/alignment-reviews/{id}/complete', {
			params: { path: { id: event.params.id } }
		});
		if (!data) return failed(response.status, problem, 'Could not complete it.');
		return {
			message: data.score == null ? 'Completed.' : `Completed: ${Math.round(data.score)}% aligned.`
		};
	},
	cancel: async (event) => {
		const { error: problem, response } = await api(event).POST(
			'/api/v1/advisory/alignment-reviews/{id}/cancel',
			{ params: { path: { id: event.params.id } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not cancel it.');
		return { message: 'Cancelled.' };
	}
};

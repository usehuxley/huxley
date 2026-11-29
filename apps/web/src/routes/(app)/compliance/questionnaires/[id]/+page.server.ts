import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const { data, response } = await api(event).GET('/api/v1/grc/questionnaires/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!data) error(response.status === 404 ? 404 : 503, 'No such questionnaire.');
	return { q: data, canAssess: user.grantedPermissions.includes('grc:assess') };
};

export const actions: Actions = {
	suggest: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/questionnaires/{id}/suggest', {
			params: { path: { id: event.params.id } }
		});
		if (!data) return failed(response.status, problem, 'Could not suggest answers.');
		return {
			message:
				data.suggested === 0
					? 'No controls matched the unanswered questions.'
					: `Suggested ${data.suggested} answer${data.suggested === 1 ? '' : 's'}. Check each before using it.`
		};
	},
	save: async (event) => {
		const form = await event.request.formData();
		const accepted = form.getAll('accept').map(String);
		const items = form
			.getAll('questionId')
			.map(String)
			.map((questionId) => ({
				questionId,
				answer: formString(form, `answer.${questionId}`) || null,
				acceptSuggestion: accepted.includes(questionId)
			}))
			.filter((i) => i.answer !== null || i.acceptSuggestion);
		if (items.length === 0) return { message: 'Nothing to save.' };
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/grc/questionnaires/{id}/answers',
			{ params: { path: { id: event.params.id } }, body: items }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save the answers.');
		return { message: 'Saved.' };
	},
	submit: async (event) => {
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/questionnaires/{id}/submit',
			{ params: { path: { id: event.params.id } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not submit it.');
		return { message: 'Marked submitted.' };
	}
};

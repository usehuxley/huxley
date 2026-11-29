import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type Outcome = components['schemas']['AssessmentResultValue'];
const OUTCOMES: Outcome[] = ['met', 'partially_met', 'not_met', 'not_applicable'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const id = event.params.id;
	const [assessment, results] = await Promise.all([
		client.GET('/api/v1/grc/assessments/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/grc/assessments/{id}/results', { params: { path: { id } } })
	]);
	if (!assessment.data)
		error(assessment.response.status === 404 ? 404 : 503, 'No such assessment.');
	return {
		assessment: assessment.data,
		results: results.data ?? [],
		canAssess: user.grantedPermissions.includes('grc:assess')
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const items = form
			.getAll('requirementId')
			.map(String)
			.map((requirementId) => {
				const r = formString(form, `result.${requirementId}`);
				return {
					requirementId,
					result: OUTCOMES.find((o) => o === r) ?? null,
					notes: formString(form, `notes.${requirementId}`) || null
				};
			});
		if (items.length === 0) return { message: 'Nothing to save.' };
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/grc/assessments/{id}/results',
			{
				params: { path: { id: event.params.id } },
				body: items
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save them.');
		return { message: 'Saved.' };
	},
	complete: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/assessments/{id}/complete',
			{
				params: { path: { id: event.params.id } },
				body: {
					acceptSuggestions: form.get('acceptSuggestions') === 'on',
					raiseFindings: form.get('raiseFindings') === 'on'
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not complete it.');
		return { message: 'Completed.' };
	}
};

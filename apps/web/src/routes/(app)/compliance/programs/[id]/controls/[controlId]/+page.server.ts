import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const { id, controlId } = event.params;
	const [program, controls, evidence, tests, workflows] = await Promise.all([
		client.GET('/api/v1/grc/programs/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/grc/programs/{id}/controls', { params: { path: { id } } }),
		client.GET('/api/v1/grc/programs/{id}/controls/{control_id}/evidence', {
			params: { path: { id, control_id: controlId } }
		}),
		client.GET('/api/v1/grc/programs/{id}/tests', { params: { path: { id } } }),
		user.grantedPermissions.includes('workflow:read')
			? client.GET('/api/v1/workflows')
			: Promise.resolve({ data: [] })
	]);
	if (!program.data) error(program.response.status === 404 ? 404 : 503, 'No such program.');
	const control = (controls.data ?? []).find((c) => c.controlId === controlId);
	if (!control) error(404, 'That control isn’t in this program.');
	return {
		program: program.data,
		control,
		evidence: evidence.data ?? [],
		tests: (tests.data ?? []).filter((t) => t.controlId === controlId),
		workflows: (Array.isArray(workflows.data) ? workflows.data : []).map((w) => ({
			value: w.id,
			label: w.name
		})),
		canAssess: user.grantedPermissions.includes('grc:assess')
	};
};

export const actions: Actions = {
	addEvidence: async (event) => {
		const form = await event.request.formData();
		const kind = formString(form, 'kind') === 'link' ? 'link' : 'note';
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/programs/{id}/controls/{control_id}/evidence',
			{
				params: { path: { id: event.params.id, control_id: event.params.controlId } },
				body: {
					kind,
					title: formString(form, 'title'),
					body: formString(form, 'body') || null,
					url: formString(form, 'url') || null,
					validUntil: formString(form, 'validUntil') || null,
					supersedes: formString(form, 'supersedes') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not keep it.');
		return { message: 'Kept.' };
	},
	upload: async (event) => {
		const form = await event.request.formData();
		const file = form.get('file');
		if (!(file instanceof File) || file.size === 0) return fail(400, { message: 'Choose a file.' });
		const body = new FormData();
		for (const k of ['title', 'validUntil', 'supersedes']) {
			const v = formString(form, k).trim();
			if (v) body.append(k, v);
		}
		body.append('file', file, file.name);
		const res = await fetch(
			`${apiUrl}/api/v1/grc/programs/${encodeURIComponent(event.params.id)}/controls/${encodeURIComponent(event.params.controlId)}/evidence/file`,
			{ method: 'POST', headers: apiHeaders(event), body }
		);
		const data: unknown = await res.json().catch(() => null);
		if (!res.ok) return failed(res.status, data, 'Could not keep the file.');
		return { message: 'Kept.' };
	},
	addTest: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/grc/programs/{id}/tests', {
			params: { path: { id: event.params.id } },
			body: {
				controlId: event.params.controlId,
				name: formString(form, 'name'),
				description: formString(form, 'description') || null,
				workflowId: formString(form, 'workflowId') || null,
				validityDays: Number(formString(form, 'validityDays') || '30')
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Added. Have its workflow record results with this test’s ID.' };
	},
	toggleTest: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/control-tests/{id}', {
			params: { path: { id: formString(form, 'testId') } },
			body: {
				controlId: event.params.controlId,
				name: formString(form, 'name'),
				workflowId: formString(form, 'workflowId') || null,
				validityDays: Number(formString(form, 'validityDays')),
				active: formString(form, 'active') === 'true'
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not change it.');
		return { message: 'Saved.' };
	},
	deleteTest: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE('/api/v1/grc/control-tests/{id}', {
			params: { path: { id: formString(form, 'testId') } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		return { message: 'Removed.' };
	}
};

import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const [list, orgs, programs] = await Promise.all([
		client.GET('/api/v1/grc/questionnaires'),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/grc/programs')
	]);
	if (!list.data) error(list.response.status === 403 ? 403 : 503, 'Could not load questionnaires.');
	const all = orgs.data ?? [];
	return {
		questionnaires: list.data,
		orgs: [
			...all
				.filter((o) => o.kind === 'client')
				.sort((a, b) => a.name.localeCompare(b.name))
				.map((o) => ({ value: o.id, label: o.name })),
			...all
				.filter((o) => o.kind === 'provider')
				.map((o) => ({ value: o.id, label: `${o.name} (your MSP)` }))
		],
		programs: (programs.data ?? []).map((p) => ({ value: p.id, label: p.name, orgId: p.orgId })),
		canAssess: user.grantedPermissions.includes('grc:assess')
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const file = form.get('file');
		const csv = file instanceof File && file.size > 0 ? await file.text() : formString(form, 'csv');
		const questions = formString(form, 'questions')
			.split('\n')
			.map((q) => q.trim())
			.filter(Boolean)
			.map((question) => ({ question }));
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/questionnaires', {
			body: {
				orgId: formString(form, 'orgId'),
				programId: formString(form, 'programId') || null,
				name: formString(form, 'name'),
				requester: formString(form, 'requester') || null,
				dueOn: formString(form, 'dueOn') || null,
				questions,
				csv: csv || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not start it.');
		redirect(303, `/compliance/questionnaires/${data.id}`);
	}
};

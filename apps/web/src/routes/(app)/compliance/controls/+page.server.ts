import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	const controls = await api(event).GET('/api/v1/grc/controls');
	if (!controls.data)
		error(controls.response.status === 403 ? 403 : 503, 'Could not load controls.');
	return { controls: controls.data, canManage };
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/controls', {
			body: {
				ref: formString(form, 'ref'),
				name: formString(form, 'name'),
				category: formString(form, 'category') || null,
				description: formString(form, 'description') || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/compliance/controls/${data.id}`);
	}
};

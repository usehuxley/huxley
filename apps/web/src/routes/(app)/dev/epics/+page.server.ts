import { error, fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { devRefs, epicOf } from '#lib/dev/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const refs = await devRefs(event);
	const { data, response } = await api(event).GET('/api/v1/dev/epics');
	if (!data) error(response.status, 'You can’t see development work.');
	const { user } = await event.parent();
	return { epics: data, refs, canWrite: user.grantedPermissions.includes('dev:write') };
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/epics', {
			body: { orgId: formString(form, 'orgId'), epic: epicOf(form) }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not create it.') });
		}
		redirect(303, `/dev/epics/${data.id}`);
	}
};

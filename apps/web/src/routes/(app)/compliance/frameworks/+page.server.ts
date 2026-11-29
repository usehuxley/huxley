import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed, importFramework } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	const client = api(event);
	const [installed, builtin] = await Promise.all([
		client.GET('/api/v1/grc/frameworks'),
		client.GET('/api/v1/grc/frameworks/builtin')
	]);
	if (!installed.data)
		error(installed.response.status === 403 ? 403 : 503, 'Could not load frameworks.');
	return { frameworks: installed.data, builtin: builtin.data ?? [], canManage };
};

export const actions: Actions = {
	install: async (event) => {
		const form = await event.request.formData();
		const key = formString(form, 'key');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/frameworks/builtin/{key}', {
			params: { path: { key } }
		});
		if (!data) return failed(response.status, problem, 'Could not install it.');
		return { message: data.created ? 'Installed.' : 'It was already installed.' };
	},
	import: importFramework
};

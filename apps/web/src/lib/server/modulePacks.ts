import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** Whether the built-in packs a module relies on are set up (sc-197). */
export async function modulePacks(event: RequestEvent, module: 'billing' | 'expenses') {
	const { data } = await api(event).GET('/api/v1/packs/module-packs/{module}', {
		params: { path: { module } }
	});
	return { packs: data?.packs ?? [], canInstall: data?.canInstall ?? false };
}

/** The `installModulePack` form action: installs one with its triggers on. */
export async function installModulePack(event: RequestEvent) {
	const form = await event.request.formData();
	const module = formString(form, 'module');
	const [owner = '', name = ''] = formString(form, 'key').split('/');
	const {
		data,
		error: problem,
		response
	} = await api(event).POST('/api/v1/packs/module-packs/{module}/{owner}/{name}', {
		params: { path: { module, owner, name } }
	});
	if (!data) {
		return fail(response.status, {
			packMessage: problemMessage(problem, 'Could not install it.')
		});
	}
	return { packMessage: 'Installed. It works from now on.' };
}

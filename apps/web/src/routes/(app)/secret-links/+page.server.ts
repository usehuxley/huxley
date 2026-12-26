import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { parent, url } = event;
	const { user } = await parent();
	if (!user.activeModules.includes('secret_links')) error(404, 'Secret links are turned off.');
	const client = api(event);
	const live = url.searchParams.get('live') === '1';
	const mine = url.searchParams.get('mine') === '1';
	const [links, requests, settings, orgs, setup] = await Promise.all([
		client.GET('/api/v1/secret-links', { params: { query: { live, mine } } }),
		client.GET('/api/v1/secret-requests', { params: { query: { mine } } }),
		client.GET('/api/v1/secret-links/settings'),
		client.GET('/api/v1/orgs'),
		// "Secret received" notices come from a required pack (sc-349).
		modulePacks(event, 'secret_links')
	]);
	if (!links.data || !settings.data) {
		error(links.response.status === 403 ? 403 : 503, 'Could not load secret links.');
	}
	return {
		links: links.data,
		// Requests (sc-325): open and answered ones, unless "Live only" is off.
		requests: (requests.data ?? []).filter((r) => !live || r.state !== 'closed'),
		settings: settings.data,
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name })),
		live,
		mine,
		canCreate: user.grantedPermissions.includes('secret_link:create'),
		setup
	};
};

export const actions: Actions = {
	installModulePack,
	expire: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { error: e, response } = await api(event).POST('/api/v1/secret-links/{id}/expire', {
			params: { path: { id } }
		});
		if (!response.ok)
			return fail(response.status, { message: problemMessage(e, 'Could not expire it.') });
		return { message: 'Expired: its secret is deleted.' };
	},
	delete: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { error: e, response } = await api(event).DELETE('/api/v1/secret-links/{id}', {
			params: { path: { id } }
		});
		if (!response.ok)
			return fail(response.status, { message: problemMessage(e, 'Could not delete it.') });
		return { message: 'Deleted.' };
	}
};

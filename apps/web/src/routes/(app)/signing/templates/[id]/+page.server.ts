import { error, fail, redirect } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import { failed, payload } from '#lib/signing/server.ts';
import type { Actions, PageServerLoad } from './$types';

type TemplateInput = components['schemas']['SignTemplateInput'];
type UseTemplate = components['schemas']['UseSignTemplate'];

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const t = await client.GET('/api/v1/sign/templates/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!t.data) error(t.response.status === 404 ? 404 : 503, 'Template not found.');
	const [orgs, users] = await Promise.all([
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/users', { params: { query: { limit: 200, kind: 'human' } } })
	]);
	const { user } = await event.parent();
	return {
		template: t.data,
		orgs: (orgs.data ?? [])
			.filter((o) => o.kind === 'client' || o.kind === 'provider')
			.map((o) => ({
				value: o.id,
				label: o.kind === 'provider' ? `${o.name} (internal)` : o.name
			})),
		users: (users.data?.items ?? [])
			.filter((u) => u.status === 'active')
			.map((u) => ({ value: u.id, label: u.displayName })),
		canWrite: user.grantedPermissions.includes('sign:template:write'),
		canSend: user.grantedPermissions.includes('sign:send')
	};
};

const path = (event: { params: { id: string } }) => ({ params: { path: { id: event.params.id } } });

export const actions: Actions = {
	save: async (event) => {
		const body = payload<TemplateInput>(await event.request.formData());
		if (!body) return fail(400, { message: 'That didn’t work. Try again.' });
		const {
			data,
			error: e,
			response
		} = await api(event).PUT('/api/v1/sign/templates/{id}', {
			...path(event),
			body
		});
		if (!data) return failed(response.status, e, 'Could not save the template.');
		return { message: 'Saved.' };
	},
	use: async (event) => {
		const body = payload<UseTemplate>(await event.request.formData());
		if (!body) return fail(400, { message: 'That didn’t work. Try again.' });
		const {
			data,
			error: e,
			response
		} = await api(event).POST('/api/v1/sign/templates/{id}/use', { ...path(event), body });
		if (!data) return failed(response.status, e, 'Could not start an envelope.');
		redirect(303, `/signing/${data.id}`);
	},
	delete: async (event) => {
		const { response, error: e } = await api(event).DELETE(
			'/api/v1/sign/templates/{id}',
			path(event)
		);
		if (!response.ok) return failed(response.status, e, 'Could not delete it.');
		redirect(303, '/signing/templates');
	}
};

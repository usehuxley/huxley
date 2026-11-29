import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed, mapControl, unmapControl } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	const client = api(event);
	const control = await client.GET('/api/v1/grc/controls/{id}', {
		params: { path: { id: event.params.id } }
	});
	if (!control.data) error(control.response.status === 404 ? 404 : 503, 'No such control.');
	const q = event.url.searchParams.get('q')?.trim() ?? '';
	const mapped = new Set(control.data.mappings.map((m) => m.requirementId));
	const hits =
		canManage && q
			? ((await client.GET('/api/v1/grc/requirements', { params: { query: { q } } })).data ?? [])
			: [];
	return {
		control: control.data,
		q,
		hits: hits.filter((h) => !mapped.has(h.id)),
		canManage
	};
};

export const actions: Actions = {
	mapControl,
	unmapControl,
	save: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/controls/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				ref: formString(form, 'ref'),
				name: formString(form, 'name'),
				category: formString(form, 'category') || null,
				description: formString(form, 'description') || null,
				active: form.get('active') === 'on',
				version: Number(formString(form, 'version'))
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	remove: async (event) => {
		const { error: problem, response } = await api(event).DELETE('/api/v1/grc/controls/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		redirect(303, '/compliance/controls');
	}
};

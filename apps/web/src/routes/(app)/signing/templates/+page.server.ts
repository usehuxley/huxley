import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed, uploadPdf } from '#lib/signing/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [list, orgs] = await Promise.all([
		client.GET('/api/v1/sign/templates'),
		client.GET('/api/v1/orgs')
	]);
	if (list.response.status === 404) error(404, 'Document signing is turned off.');
	if (!list.data) error(list.response.status === 403 ? 403 : 503, 'Could not load templates.');
	const { user } = await event.parent();
	return {
		templates: list.data,
		orgs: (orgs.data ?? [])
			.filter((o) => o.kind === 'provider')
			.map((o) => ({ value: o.id, label: o.name })),
		canWrite: user.grantedPermissions.includes('sign:template:write')
	};
};

export const actions: Actions = {
	upload: async (event) => {
		const form = await event.request.formData();
		const file = form.get('file');
		if (!(file instanceof File) || file.size === 0) return fail(400, { message: 'Choose a PDF.' });
		const res = await uploadPdf(event, '/api/v1/sign/templates/upload', file, {
			orgId: formString(form, 'orgId'),
			name: formString(form, 'name').trim()
		});
		if (!res.ok) return failed(res.status, res.json, 'Could not upload the PDF.');
		redirect(303, `/signing/templates/${(res.json as { id: string }).id}`);
	}
};

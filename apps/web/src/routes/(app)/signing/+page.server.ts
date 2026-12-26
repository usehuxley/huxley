import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { failed, uploadPdf } from '#lib/signing/server.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

const STATUSES = ['draft', 'sent', 'completed', 'declined', 'voided', 'expired'] as const;

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const status = STATUSES.find((s) => s === params.get('status'));
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') ?? '';
	const client = api(event);
	const [list, orgs, templates, setup] = await Promise.all([
		client.GET('/api/v1/sign/envelopes', {
			params: { query: { status, q: q || undefined, orgId: orgId || undefined, limit: 200 } }
		}),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/sign/templates'),
		// Envelope outcome notices come from a required pack (sc-349).
		modulePacks(event, 'signing')
	]);
	if (list.response.status === 404) error(404, 'Document signing is turned off.');
	if (!list.data) error(list.response.status === 403 ? 403 : 503, 'Could not load envelopes.');
	const { user } = await event.parent();
	return {
		envelopes: list.data,
		status: status ?? '',
		q,
		orgId,
		orgs: (orgs.data ?? [])
			.filter((o) => o.kind === 'client' || o.kind === 'provider')
			.map((o) => ({
				value: o.id,
				label: o.kind === 'provider' ? `${o.name} (internal)` : o.name
			})),
		templates: (templates.data ?? []).map((t) => ({ value: t.id, label: t.name })),
		canSend: user.grantedPermissions.includes('sign:send'),
		setup
	};
};

export const actions: Actions = {
	installModulePack,
	upload: async (event) => {
		const form = await event.request.formData();
		const file = form.get('file');
		if (!(file instanceof File) || file.size === 0) return fail(400, { message: 'Choose a PDF.' });
		const orgId = formString(form, 'orgId');
		if (!orgId) return fail(400, { message: 'Choose who it’s for.' });
		const res = await uploadPdf(event, '/api/v1/sign/envelopes/upload', file, {
			orgId,
			title: formString(form, 'title').trim()
		});
		if (!res.ok) return failed(res.status, res.json, 'Could not upload the PDF.');
		redirect(303, `/signing/${(res.json as { id: string }).id}`);
	}
};

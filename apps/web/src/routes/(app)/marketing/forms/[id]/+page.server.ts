import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/sales/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const [found, signups, lists, campaigns] = await Promise.all([
		client.GET('/api/v1/marketing/forms/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/marketing/forms/{id}/signups', { params: { path: { id } } }),
		client.GET('/api/v1/marketing/lists'),
		client.GET('/api/v1/marketing/campaign-options')
	]);
	if (found.response.status === 404) error(404, 'Sign-up form not found.');
	if (!found.data) error(503, 'Could not load the form.');
	const { user } = await event.parent();
	return {
		form: found.data,
		signups: signups.data ?? [],
		lists: (lists.data ?? [])
			.filter((l) => l.kind === 'static')
			.map((l) => ({ value: l.id, label: l.name })),
		campaigns: (campaigns.data ?? []).map((c) => ({ value: c.id, label: c.name })),
		// The hook is served by the API, behind the same address.
		link: `${event.url.origin}/hooks/marketing/forms/${found.data.slug}`,
		canManage: user.grantedPermissions.includes('marketing:manage')
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback), errors: fieldErrors(problem) });

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/marketing/forms/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				title: formString(form, 'title'),
				intro: formString(form, 'intro'),
				consentText: formString(form, 'consentText'),
				askCompany: form.has('askCompany'),
				confirm: form.has('confirm'),
				listId: formString(form, 'listId') || null,
				campaignId: formString(form, 'campaignId') || null,
				thanks: formString(form, 'thanks'),
				active: form.has('active'),
				version: Number(formString(form, 'version'))
			}
		});
		if (!data) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/marketing/forms/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		redirect(303, '/marketing/forms');
	}
};

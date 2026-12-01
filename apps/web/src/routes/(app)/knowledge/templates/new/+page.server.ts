import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { templateFields } from '#lib/kb/form.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('kb:publish')) error(403, 'You may not keep templates.');
	const client = api(event);
	// ?from=<article>: start from an article's working copy.
	const from = event.url.searchParams.get('from');
	const [orgs, categories, article] = await Promise.all([
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/kb/categories'),
		from ? client.GET('/api/v1/kb/articles/{id}', { params: { path: { id: from } } }) : null
	]);
	if (categories.response.status === 404) error(404, 'The knowledge base is turned off.');
	const list = orgs.data ?? [];
	const a = article?.data;
	// The article's organization first, else the root (the MSP).
	const first = a?.orgId ?? list.find((o) => o.parentId === null)?.id;
	return {
		orgs: [...list.filter((o) => o.id === first), ...list.filter((o) => o.id !== first)].map(
			(o) => ({ value: o.id, label: o.name })
		),
		categories: (categories.data ?? []).map((c) => ({ value: c.id, label: c.name })),
		template: a
			? {
					name: a.title,
					description: '',
					title: '',
					body: a.body,
					categoryId: a.categoryId,
					visibility: a.visibility,
					tags: a.tags
				}
			: undefined,
		fromTitle: a?.title
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/kb/templates', {
			body: { orgId: formString(form, 'orgId'), template: templateFields(form) }
		});
		if (!data) {
			return fail(response.status, {
				errors: fieldErrors(problem),
				message: problemMessage(problem, 'Could not save the template.')
			});
		}
		redirect(303, '/knowledge/templates');
	}
};

import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/sales/server.ts';
import { contactIds } from '#lib/marketing/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const q = event.url.searchParams.get('q')?.trim() || undefined;
	const [found, contacts, tags, orgs] = await Promise.all([
		client.GET('/api/v1/marketing/lists/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/marketing/lists/{id}/contacts', {
			params: { path: { id }, query: { q, limit: 500 } }
		}),
		client.GET('/api/v1/tags'),
		client.GET('/api/v1/orgs')
	]);
	if (found.response.status === 404) error(404, 'List not found.');
	if (!found.data) error(503, 'Could not load the list.');
	const list = found.data;
	const count =
		list.kind === 'dynamic'
			? ((
					await client.POST('/api/v1/marketing/audience', {
						body: { orgId: list.orgId, filter: list.filter }
					})
				).data?.count ?? null)
			: null;
	const { user } = await event.parent();
	return {
		list,
		count,
		contacts: contacts.data ?? [],
		q: q ?? '',
		tags: (tags.data ?? []).map((t) => ({ value: t.id, label: t.name })),
		companies: (orgs.data ?? [])
			.filter((o) => o.kind !== 'provider' && o.status === 'active')
			.map((o) => ({ value: o.id, label: o.name }))
			.sort((a, b) => a.label.localeCompare(b.label)),
		canManage: user.grantedPermissions.includes('marketing:manage')
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback), errors: fieldErrors(problem) });

const all = (form: FormData, name: string) => form.getAll(name).map(String).filter(Boolean);

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const kind = formString(form, 'kind') === 'dynamic' ? 'dynamic' : 'static';
		const jobTitle = formString(form, 'jobTitle').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/marketing/lists/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				description: formString(form, 'description'),
				kind,
				filter:
					kind === 'dynamic'
						? {
								orgIds: all(form, 'orgIds'),
								relationships: all(form, 'relationships'),
								companyStatuses: all(form, 'companyStatuses'),
								companyTagIds: all(form, 'companyTagIds'),
								contactTagIds: all(form, 'contactTagIds'),
								jobTitle: jobTitle || undefined,
								optedInOnly: form.has('optedInOnly'),
								withEmail: form.has('withEmail')
							}
						: {},
				version: Number(formString(form, 'version'))
			}
		});
		if (!data) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/marketing/lists/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		redirect(303, '/marketing/lists');
	},
	add: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/lists/{id}/contacts', {
			params: { path: { id: event.params.id } },
			body: { contactIds: contactIds(form) }
		});
		if (!data) return failed(response.status, problem, 'Could not add them.');
		return { message: `Added ${data.changed}.` };
	},
	remove: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/lists/{id}/contacts/remove', {
			params: { path: { id: event.params.id } },
			body: { contactIds: contactIds(form) }
		});
		if (!data) return failed(response.status, problem, 'Could not remove them.');
		return { message: `Removed ${data.changed}.` };
	}
};

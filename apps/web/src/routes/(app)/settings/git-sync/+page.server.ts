import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { isProvider } from '#lib/git-sync.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import type { Actions, PageServerLoad, RequestEvent } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const orgs = (await client.GET('/api/v1/orgs')).data ?? [];
	const orgId = event.url.searchParams.get('org') ?? orgs[0]?.id;
	if (!orgId) error(404, 'No organization to connect.');
	const { data, response } = await client.GET('/api/v1/git-sync', {
		params: { query: { orgId } }
	});
	if (response.status === 403 || response.status === 404) {
		error(403, 'You can’t set up Git sync here.');
	}
	if (!data) error(503, 'Could not load Git sync.');
	return {
		orgId,
		orgs: orgs.map((o) => ({ id: o.id, name: o.name })),
		connection: data.connection ?? null,
		log: data.log
	};
};

function orgOf(event: RequestEvent, form: FormData) {
	return formString(form, 'orgId') || event.url.searchParams.get('org') || '';
}

function body(form: FormData) {
	const token = formString(form, 'token');
	const provider = formString(form, 'provider');
	return {
		provider: isProvider(provider) ? provider : 'github',
		apiUrl: formString(form, 'apiUrl') || null,
		repository: formString(form, 'repository'),
		branch: formString(form, 'branch'),
		folder: formString(form, 'folder') || null,
		mode: formString(form, 'mode') === 'pull_request' ? 'pull_request' : 'direct',
		includeSystem: form.get('includeSystem') === 'on',
		token: token === '' ? null : token,
		enabled: form.get('enabled') === 'on'
	} as const;
}

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const orgId = orgOf(event, form);
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/git-sync', {
			params: { query: { orgId } },
			body: body(form)
		});
		if (!data) {
			return fail(response.status, {
				errors: fieldErrors(problem),
				message: problemMessage(problem, 'Could not save the connection.')
			});
		}
		return { saved: true, message: 'Saved. What’s published is committed shortly.' };
	},
	test: async (event) => {
		const orgId = orgOf(event, await event.request.formData());
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/git-sync/test', { params: { query: { orgId } } });
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'The check failed.') });
		if (!data.ok) return fail(502, { message: data.message });
		return { message: data.message };
	},
	resync: async (event) => {
		const orgId = orgOf(event, await event.request.formData());
		const { error: problem, response } = await api(event).POST('/api/v1/git-sync/resync', {
			params: { query: { orgId } }
		});
		if (response.status !== 204)
			return fail(response.status, { message: problemMessage(problem, 'Could not start it.') });
		return { message: 'Everything will be written again shortly.' };
	},
	delete: async (event) => {
		const orgId = orgOf(event, await event.request.formData());
		const { error: problem, response } = await api(event).DELETE('/api/v1/git-sync', {
			params: { query: { orgId } }
		});
		if (response.status !== 204)
			return fail(response.status, { message: problemMessage(problem, 'Could not disconnect.') });
		return { message: 'Disconnected. The repository keeps its files.' };
	}
};

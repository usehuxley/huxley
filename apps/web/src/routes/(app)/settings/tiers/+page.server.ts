import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [tiers, queues, teams, orgs] = await Promise.all([
		client.GET('/api/v1/servicedesk/tiers'),
		client.GET('/api/v1/queues'),
		client.GET('/api/v1/teams'),
		client.GET('/api/v1/orgs')
	]);
	if (tiers.response.status === 404) error(404, 'The service desk is turned off.');
	if (!tiers.data) error(503, 'Could not load the support tiers.');
	return {
		tiers: tiers.data,
		queues: (queues.data ?? []).map((q) => ({ value: q.id, label: q.name, orgId: q.orgId })),
		teams: (teams.data ?? []).map((t) => ({ value: t.id, label: t.name })),
		// Tiers usually belong to your MSP, like its queues: provider organizations.
		providers: (orgs.data ?? [])
			.filter((o) => o.kind === 'provider' && o.status === 'active')
			.map((o) => ({ value: o.id, label: o.name }))
	};
};

/** A tier's fields from its form; an empty queue or team is none. */
function tierBody(form: FormData) {
	return {
		name: formString(form, 'name'),
		description: formString(form, 'description'),
		queueId: formString(form, 'queueId') || null,
		teamId: formString(form, 'teamId') || null
	};
}

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/servicedesk/tiers', {
			body: { orgId: formString(form, 'orgId'), ...tierBody(form) }
		});
		if (response.status !== 201) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not add the tier.')
			});
		}
		return { created: true };
	},
	update: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/servicedesk/tiers/{id}', {
			params: { path: { id: formString(form, 'id') } },
			body: { ...tierBody(form), version: Number(formString(form, 'version')) }
		});
		if (response.status !== 200) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the tier.')
			});
		}
		return { saved: true };
	},
	delete: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE('/api/v1/servicedesk/tiers/{id}', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (response.status !== 204) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not delete the tier.')
			});
		}
		return { deleted: true };
	},
	reorder: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/servicedesk/tiers/order', {
			body: { orgId: formString(form, 'orgId'), ids: form.getAll('ids').map(String) }
		});
		if (response.status !== 200) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not move the tier.')
			});
		}
		return { moved: true };
	}
};

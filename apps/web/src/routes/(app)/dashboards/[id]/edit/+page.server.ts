import { error, fail, redirect } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';
import type { Actions, PageServerLoad } from './$types';

/** The sources a widget may show in the client portal (ADR-134). */
const PORTAL_SOURCES = ['tickets', 'time_entries', 'assets'];

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = { path: { id: event.params.id } };
	const { data: dashboard } = await client.GET('/api/v1/dashboards/{id}', { params });
	if (!dashboard) error(404, 'There’s no such dashboard.');
	// Only those who may change it get its draft: the rest see it.
	if (!dashboard.draft || !dashboard.orgId) {
		redirect(303, `/dashboards/${encodeURIComponent(dashboard.id)}`);
	}
	const [versions, available, catalog, orgs, tagging] = await Promise.all([
		client.GET('/api/v1/dashboards/{id}/versions', { params }),
		client.GET('/api/v1/widgets/available', { params: { query: { orgId: dashboard.orgId } } }),
		client.GET('/api/v1/analytics/sources'),
		client.GET('/api/v1/orgs'),
		// Personal dashboards take no tags.
		dashboard.ownerUserId ? null : loadItemTags(event, 'dashboard', dashboard.id)
	]);
	const { user } = await event.parent();
	return {
		dashboard,
		versions: versions.data ?? [],
		available: available.data ?? [],
		sources: catalog.data?.sources ?? [],
		portalSources: PORTAL_SOURCES,
		orgs: (orgs.data ?? []).map((o) => ({ value: o.id, label: o.name })),
		canShare: user.grantedPermissions.includes('dashboard:manage'),
		tagging,
		canManageTags: user.grantedPermissions.includes('tag:manage')
	};
};

const id = (event: { params: { id?: string } }) => ({ path: { id: event.params.id ?? '' } });

export const actions: Actions = {
	// The Tags button (shared dashboards).
	tag: itemTagAction('dashboard'),
	save: async (event) => {
		const form = await event.request.formData();
		const raw = formString(form, 'spec');
		let spec: never;
		try {
			spec = JSON.parse(raw) as never;
		} catch {
			return fail(400, { spec: raw, message: 'The dashboard could not be read.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/dashboards/{id}/draft', {
			params: id(event),
			body: { spec, revision: Number(formString(form, 'revision')) }
		});
		if (!data) {
			return fail(response.status, {
				spec: raw,
				message: problemMessage(problem, 'Could not save the draft.')
			});
		}
		return { message: 'Draft saved.' };
	},
	publish: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/dashboards/{id}/publish', {
			params: id(event),
			body: { notes: formString(form, 'notes') || null }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not publish it.') });
		}
		return { message: `Published version ${data.currentVersion}.` };
	},
	details: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).PATCH('/api/v1/dashboards/{id}', {
			params: id(event),
			body: {
				name: formString(form, 'name'),
				description: formString(form, 'description') || null,
				...(form.has('portal') ? { portal: formString(form, 'portal') === 'on' } : {}),
				...(form.has('shared') ? { shared: true } : {})
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Saved.' };
	},
	reset: async (event) => {
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dashboards/{id}/reset', { params: id(event) });
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not reset it.') });
		}
		// An organization's own version is removed: show the one above it.
		if (data.id !== event.params.id) redirect(303, `/dashboards/${data.id}`);
		redirect(303, `/dashboards/${data.id}/edit`);
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/dashboards/{id}', {
			params: id(event)
		});
		if (response.status !== 204) {
			return fail(response.status, { message: problemMessage(problem, 'Could not delete it.') });
		}
		redirect(303, '/engine/dashboards');
	}
};

import { error, fail } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { loadFolders } from '#lib/server/folders.ts';
import { reportItemActions } from '#lib/server/reports.ts';
import { loadItemTags } from '#lib/server/tags.ts';
import type { Actions, PageServerLoad } from './$types';

/** The sources a widget may show in the client portal (ADR-134). */
const PORTAL_SOURCES = ['tickets', 'time_entries', 'assets'];

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const params = { path: { id } };
	const [item, versions, tagging, folders, catalog, orgs] = await Promise.all([
		client.GET('/api/v1/widgets/{id}', { params }),
		client.GET('/api/v1/widgets/{id}/versions', { params }),
		loadItemTags(event, 'widget', id),
		loadFolders(event, 'widget'),
		client.GET('/api/v1/analytics/sources'),
		client.GET('/api/v1/orgs')
	]);
	if (item.response.status === 404) error(404, 'Widget not found.');
	if (!item.data) error(503, 'Could not load the widget.');
	const wanted = Number(event.url.searchParams.get('version'));
	const old =
		wanted && wanted !== item.data.currentVersion
			? (
					await client.GET('/api/v1/widgets/{id}/versions/{version}', {
						params: { path: { id, version: wanted } }
					})
				).data
			: undefined;
	return {
		item: item.data,
		versions: versions.data ?? [],
		old: old ?? null,
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null })),
		sources: catalog.data?.sources ?? [],
		portalSources: PORTAL_SOURCES,
		orgs: (orgs.data ?? []).map((o) => ({ value: o.id, label: o.name }))
	};
};

export const actions: Actions = {
	...reportItemActions('widgets', '/widgets'),
	/** A built-in widget back to what Huxley ships, as its next version. */
	reset: async (event) => {
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/widgets/{id}/reset', {
			params: { path: { id: event.params.id } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not reset it.') });
		}
		return { message: `Reset to the built-in widget: version ${data.currentVersion} published.` };
	}
};

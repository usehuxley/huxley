import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { homeOrg } from '#lib/dashboards/server.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

const PLACES = ['home', 'company', 'portal'] as const;
type Place = (typeof PLACES)[number];

/** The sources a widget may show in the client portal (ADR-134). */
const PORTAL_SOURCES = ['tickets', 'time_entries', 'assets'];

function placeOf(raw: string | undefined): Place {
	const place = PLACES.find((p) => p === raw);
	if (!place) error(404, 'There’s no such page.');
	return place;
}

export const load: PageServerLoad = async (event) => {
	const place = placeOf(event.params.place);
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('dashboard:manage')) {
		error(403, 'Changing page widgets needs dashboard:manage.');
	}
	const orgId = await homeOrg(event);
	if (!orgId) error(404, 'You need access to an organization.');
	const client = api(event);
	const [found, available, catalog, orgs] = await Promise.all([
		client.GET('/api/v1/widget-layouts/{place}', {
			params: { path: { place }, query: { orgId } }
		}),
		client.GET('/api/v1/widgets/available', { params: { query: { orgId } } }),
		client.GET('/api/v1/analytics/sources'),
		client.GET('/api/v1/orgs')
	]);
	if (!found.data) error(found.response.status === 403 ? 403 : 404, 'There’s no such page.');
	return {
		place,
		orgId,
		found: found.data,
		available: (available.data ?? []).filter(
			(w) => place !== 'portal' || (w.spec.portal && PORTAL_SOURCES.includes(w.spec.query.source))
		),
		sources: catalog.data?.sources ?? [],
		portalSources: PORTAL_SOURCES,
		orgs: (orgs.data ?? []).map((o) => ({ value: o.id, label: o.name }))
	};
};

export const actions: Actions = {
	save: async (event) => {
		const place = placeOf(event.params.place);
		const form = await event.request.formData();
		const raw = formString(form, 'spec');
		let spec: never;
		try {
			spec = JSON.parse(raw) as never;
		} catch {
			return fail(400, { spec: raw, message: 'The layout could not be read.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/widget-layouts/{place}', {
			params: { path: { place } },
			body: { orgId: formString(form, 'orgId'), spec }
		});
		if (!data) {
			return fail(response.status, {
				spec: raw,
				message: problemMessage(problem, 'Could not save it.')
			});
		}
		return { message: 'Saved.' };
	},
	clear: async (event) => {
		const place = placeOf(event.params.place);
		const form = await event.request.formData();
		const { response, error: problem } = await api(event).DELETE('/api/v1/widget-layouts/{place}', {
			params: { path: { place }, query: { orgId: formString(form, 'orgId') } }
		});
		if (response.status !== 204) {
			return fail(response.status, { message: problemMessage(problem, 'Could not change it.') });
		}
		return { message: 'This organization uses the one above now.' };
	}
};

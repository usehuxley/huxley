import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') ?? '';
	const client = api(event);
	const [templates, orgs] = await Promise.all([
		client.GET('/api/v1/project-templates', {
			params: { query: { q: q || undefined, orgId: orgId || undefined } }
		}),
		client.GET('/api/v1/orgs')
	]);
	if (templates.response.status === 404) error(404, 'Projects are turned off.');
	return {
		templates: templates.data ?? [],
		q,
		orgId,
		// Templates belong to the provider organizations.
		providers: (orgs.data ?? [])
			.filter((o) => o.kind === 'provider')
			.map((o) => ({ value: o.id, label: o.name }))
	};
};

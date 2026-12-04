import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { specFrom } from '#lib/integrations/spec.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [integrations, orgs, connections] = await Promise.all([
		client.GET('/api/v1/integrations/overview'),
		client.GET('/api/v1/orgs'),
		// Empty without connection:read: the list then shows no connections.
		client.GET('/api/v1/connections')
	]);
	if (!integrations.data) error(503, 'Could not load integrations.');
	// Integrations come as packs: those in the configured registries whose
	// newest version adds one (empty without pack:install).
	const root = orgs.data?.[0]?.id;
	const registries = root
		? ((await client.GET('/api/v1/packs/registry', { params: { query: { orgId: root } } })).data ??
			[])
		: [];
	const fromRegistries = registries.flatMap((registry) =>
		registry.packs
			.filter((pack) => (pack.versions[0]?.contents.integrations ?? []).length > 0)
			.map((pack) => ({
				registry: registry.registry,
				registryName: registry.name,
				key: pack.key,
				name: pack.name,
				description: pack.description,
				version: pack.versions[0].version,
				integrations: pack.versions[0].contents.integrations ?? []
			}))
	);
	return {
		integrations: integrations.data,
		connections: connections.data ?? [],
		orgs: orgs.data ?? [],
		fromRegistries,
		registriesConfigured: registries.length > 0
	};
};

export const actions: Actions = {
	import: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const key = formString(form, 'key').trim();
		const spec = await specFrom(form);
		if (!orgId || !spec.trim()) {
			return fail(400, { message: 'Choose an organization and give a spec (paste or upload).' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/integrations', {
			body: { orgId, key: key || null, spec }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not import the spec.')
			});
		}
		redirect(303, `/integrations/${data.id}`);
	}
};

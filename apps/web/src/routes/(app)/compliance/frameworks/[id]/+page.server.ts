import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed, mapControl } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { canManage } = complianceAccess(user);
	const client = api(event);
	const id = event.params.id;
	const framework = await client.GET('/api/v1/grc/frameworks/{id}', {
		params: { path: { id } }
	});
	if (!framework.data) error(framework.response.status === 404 ? 404 : 503, 'No such framework.');
	const params = event.url.searchParams;
	const versions = framework.data.versions;
	const version =
		versions.find((v) => v.id === params.get('version')) ??
		versions.find((v) => v.current) ??
		versions[0];
	if (!version) error(404, 'This framework has no versions.');
	const q = params.get('q')?.trim() || undefined;
	const profileId = version.profiles.find((p) => p.id === params.get('profile'))?.id;
	const unmapped = params.get('unmapped') === 'on';
	const [requirements, controls] = await Promise.all([
		client.GET('/api/v1/grc/framework-versions/{id}/requirements', {
			params: { path: { id: version.id }, query: { q, profileId, unmapped } }
		}),
		canManage ? client.GET('/api/v1/grc/controls') : Promise.resolve({ data: [] })
	]);
	return {
		framework: framework.data,
		version,
		requirements: requirements.data ?? [],
		controls: (controls.data ?? []).filter((c) => c.active),
		filters: { q: q ?? '', profileId: profileId ?? '', unmapped },
		canManage
	};
};

export const actions: Actions = {
	mapControl,
	makeCurrent: async (event) => {
		const form = await event.request.formData();
		const versionId = formString(form, 'versionId');
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/framework-versions/{id}/current',
			{ params: { path: { id: versionId } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not change it.');
		return { message: 'New programs will use this version.' };
	},
	remove: async (event) => {
		const { error: problem, response } = await api(event).DELETE('/api/v1/grc/frameworks/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		redirect(303, '/compliance/frameworks');
	}
};

import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const params = event.url.searchParams;
	const q = params.get('q')?.trim() ?? '';
	const orgId = params.get('org') || undefined;
	const archived = params.get('archived') === 'on';
	const [programs, frameworks, orgs] = await Promise.all([
		client.GET('/api/v1/grc/programs', {
			params: { query: { archived, orgId, q: q || undefined } }
		}),
		client.GET('/api/v1/grc/frameworks'),
		client.GET('/api/v1/orgs')
	]);
	if (!programs.data)
		error(programs.response.status === 403 ? 403 : 503, 'Could not load programs.');
	const all = orgs.data ?? [];
	return {
		programs: programs.data,
		filters: { q, orgId: orgId ?? '', archived },
		// Each framework's current version, to start a program with.
		versions: (frameworks.data ?? []).flatMap((f) => {
			const v = f.versions.find((x) => x.current) ?? f.versions[0];
			return v ? [{ id: v.id, label: `${f.name} ${v.version}`, profiles: v.profiles }] : [];
		}),
		orgs: [
			...all
				.filter((o) => o.kind === 'client')
				.sort((a, b) => a.name.localeCompare(b.name))
				.map((o) => ({ value: o.id, label: o.name })),
			...all
				.filter((o) => o.kind === 'provider')
				.map((o) => ({ value: o.id, label: `${o.name} (your MSP)` }))
		],
		canCreate: user.grantedPermissions.includes('grc:assess')
	};
};

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const versionId = formString(form, 'versionId');
		const profileId = formString(form, 'profileId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/programs', {
			body: {
				orgId: formString(form, 'orgId'),
				name: formString(form, 'name'),
				description: formString(form, 'description') || null,
				frameworks: versionId ? [{ versionId, profileId: profileId || null }] : []
			}
		});
		if (!data) return failed(response.status, problem, 'Could not start it.');
		redirect(303, `/compliance/programs/${data.id}`);
	}
};

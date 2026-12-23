import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors, parseProviderForm } from '#lib/server/sso.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [providers, policy, roles, orgs] = await Promise.all([
		client.GET('/api/v1/security/sso/providers'),
		client.GET('/api/v1/security/mfa-policy'),
		client.GET('/api/v1/roles'),
		client.GET('/api/v1/orgs')
	]);
	if (providers.response.status === 403 || policy.response.status === 403) {
		error(403, 'You cannot manage single sign-on.');
	}
	if (!providers.data) error(503, 'Could not load identity providers.');
	if (!policy.data || !roles.data || !orgs.data) error(503, 'Could not load the MFA requirements.');
	return {
		providers: providers.data,
		redirectUri: `${event.url.origin}/login/oidc/callback`,
		policy: policy.data,
		roles: roles.data,
		orgs: orgs.data.filter((o) => o.status === 'active')
	};
};

async function setRequirement(event: Parameters<Actions[string]>[0], kind: 'roles' | 'orgs') {
	const form = await event.request.formData();
	const required = formString(form, 'required') === 'true';
	const id = formString(form, 'id');
	const client = api(event);
	const { response, error: problem } =
		kind === 'roles'
			? await client.PUT('/api/v1/security/mfa-policy/roles/{id}', {
					params: { path: { id } },
					body: { required }
				})
			: await client.PUT('/api/v1/security/mfa-policy/orgs/{id}', {
					params: { path: { id } },
					body: { required }
				});
	if (response.status !== 204) {
		return fail(response.status, {
			policyMessage: problemMessage(problem, 'Could not change the requirement.')
		});
	}
	return {
		policyMessage: required ? 'Multi-factor sign-in required.' : 'Requirement removed.'
	};
}

export const actions: Actions = {
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/security/sso/providers', { body: parseProviderForm(form) });
		if (!data) {
			return fail(response.status, {
				errors: fieldErrors(problem),
				message: problemMessage(problem, 'Could not add the provider.')
			});
		}
		redirect(303, `/settings/sso/${data.id}`);
	},

	setRole: (event) => setRequirement(event, 'roles'),

	setOrg: (event) => setRequirement(event, 'orgs')
};

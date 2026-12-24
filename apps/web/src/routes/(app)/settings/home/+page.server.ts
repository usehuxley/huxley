import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { homeOrg } from '#lib/dashboards/server.ts';
import { assignTargets, atOrAbove, removeHome, setHome } from '#lib/home/assign.server.ts';
import type { Actions, PageServerLoad } from './$types';

/** Settings → Home Dashboards (sc-263): which dashboard each person's home page shows. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('dashboard:manage')) {
		error(403, 'You can’t manage Home dashboards.');
	}
	const org = await homeOrg(event);
	if (!org) error(404, 'There’s no organization here.');
	const client = api(event);
	const person = event.url.searchParams.get('person');
	const [assigned, dashboards, targets, choice, preview] = await Promise.all([
		client.GET('/api/v1/home-dashboards', { params: { query: { orgId: org } } }),
		client.GET('/api/v1/dashboards', { params: { query: { orgId: org } } }),
		assignTargets(event),
		client.GET('/api/v1/home-dashboards/settings', { params: { query: { orgId: org } } }),
		person
			? client.GET('/api/v1/home-dashboards/preview', { params: { query: { userId: person } } })
			: null
	]);
	if (!assigned.data) error(assigned.response.status, 'You can’t manage Home dashboards here.');
	// Shared dashboards of this organization or above it.
	const above = atOrAbove(targets.allOrgs, org);
	return {
		org,
		assignments: assigned.data,
		dashboards: (dashboards.data ?? [])
			.filter((d) => !d.ownerUserId && d.orgId && above.has(d.orgId))
			.map((d) => ({
				value: d.id,
				label: d.orgId === org ? d.name : `${d.name} (${d.orgName ?? 'above'})`
			})),
		orgs: targets.orgs,
		teams: targets.teams,
		roles: targets.roles,
		choice: choice.data ?? null,
		// Who sees what (sc-284): one person's Home dashboard, and why.
		preview: preview
			? preview.data
				? { found: preview.data, problem: null }
				: {
						found: null,
						problem:
							preview.response.status === 403
								? 'You can’t see Home dashboards for that person: you need to manage dashboards at their organization.'
								: 'There’s no such person, or you can’t manage dashboards at their organization.'
					}
			: null
	};
};

/** Whether people here may choose their own Home dashboard: `allow`, `deny` or `inherit`. */
async function setChoice(event: Parameters<Actions[string]>[0]) {
	const form = await event.request.formData();
	const value = formString(form, 'selfChoice');
	const { data, error: problem } = await api(event).PUT('/api/v1/home-dashboards/settings', {
		body: {
			orgId: formString(form, 'orgId'),
			selfChoice: value === 'allow' ? true : value === 'deny' ? false : null
		}
	});
	if (!data) {
		return fail(422, { home: problemMessage(problem, 'Could not save that.') });
	}
	return { message: 'Saved.' };
}

export const actions: Actions = {
	setHome,
	removeHome,
	setChoice
};

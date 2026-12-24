import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

type Option = { value: string; label: string };

/**
 * Who a Home dashboard can be assigned to (sc-263): the organizations you
 * can see, the teams and roles, and the active people you can list.
 */
export async function assignTargets(event: RequestEvent) {
	const client = api(event);
	const [orgs, audiences, users] = await Promise.all([
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/dashboard-audiences'),
		client.GET('/api/v1/users', { params: { query: { limit: 200, kind: 'human' } } })
	]);
	const all = orgs.data ?? [];
	const named = (list: { id: string; name: string }[] | undefined): Option[] =>
		(list ?? []).map((t) => ({ value: t.id, label: t.name }));
	return {
		allOrgs: all,
		orgs: all.map((o) => ({ value: o.id, label: o.name })),
		teams: named(audiences.data?.teams),
		roles: named(audiences.data?.roles),
		people: (users.data?.items ?? [])
			.filter((u) => u.status === 'active')
			.map((u) => ({ value: u.id, label: u.displayName }))
	};
}

/** `org` and the organizations above it. */
export function atOrAbove(
	orgs: { id: string; parentId?: string | null }[],
	org: string
): Set<string> {
	const out = new Set<string>();
	let at: string | null | undefined = org;
	while (at && !out.has(at)) {
		out.add(at);
		at = orgs.find((o) => o.id === at)?.parentId;
	}
	return out;
}

/** The form's assignment: `orgId`, `target`, `targetId`, `dashboardId`, `priority`. */
export async function setHome(event: RequestEvent) {
	const form = await event.request.formData();
	const target = formString(form, 'target') as 'org' | 'role' | 'team' | 'user';
	const { data, error: problem } = await api(event).POST('/api/v1/home-dashboards', {
		body: {
			orgId: formString(form, 'orgId'),
			target,
			targetId: target === 'org' ? null : formString(form, 'targetId') || null,
			dashboardId: formString(form, 'dashboardId'),
			priority: Number(formString(form, 'priority')) || 0
		}
	});
	if (!data) {
		return fail(422, { home: problemMessage(problem, 'Could not set the Home dashboard.') });
	}
	return { message: 'Home dashboard set.', homeSet: data.id };
}

export async function removeHome(event: RequestEvent) {
	const form = await event.request.formData();
	const { response, error: problem } = await api(event).DELETE('/api/v1/home-dashboards/{id}', {
		params: { path: { id: formString(form, 'id') } }
	});
	if (response.status !== 204) {
		return fail(response.status, {
			home: problemMessage(problem, 'Could not remove the Home dashboard.')
		});
	}
	return { message: 'Home dashboard removed.' };
}

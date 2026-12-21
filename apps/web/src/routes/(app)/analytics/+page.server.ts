import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

/** One row of the list: a dashboard to open, or a report to download. */
type Entry = {
	id: string;
	kind: 'dashboard' | 'report';
	name: string;
	description: string | null;
	orgId: string | null;
	/** Built-in, shared or personal (dashboards); data report (reports). */
	group: 'builtin' | 'shared' | 'personal' | 'report';
	updatedAt: string | null;
};

/**
 * Every dashboard and data report the viewer can open: dashboards with
 * `dashboard:read` (built-in ones, shared ones meant for them, their own),
 * and published data reports with `report:read`. Record reports (an
 * invoice's look) render from their records, so they aren't here.
 */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const can = (p: string) => user.grantedPermissions.includes(p);
	if (!can('dashboard:read') && !can('report:read')) {
		error(403, 'You can’t see reports or dashboards.');
	}
	const client = api(event);
	const [dashboards, reports, orgs] = await Promise.all([
		can('dashboard:read') ? client.GET('/api/v1/dashboards') : null,
		can('report:read') ? client.GET('/api/v1/reports') : null,
		client.GET('/api/v1/orgs')
	]);
	const entries: Entry[] = [
		...(dashboards?.data ?? []).map((d): Entry => ({
			// A built-in opens by its key: the version your organization sees
			// (an organization's own, or the built-in itself; sc-170).
			id: d.builtinKey ?? d.id,
			kind: 'dashboard',
			name: d.name,
			description: d.description ?? null,
			orgId: d.orgId ?? null,
			group: d.builtinKey ? 'builtin' : d.ownerUserId ? 'personal' : 'shared',
			updatedAt: d.updatedAt ?? null
		})),
		...(reports?.data ?? [])
			.filter((r) => !r.record && !r.archived && r.currentVersion)
			.map((r): Entry => ({
				id: r.id,
				kind: 'report',
				name: r.name,
				description: r.description ?? null,
				orgId: r.orgId,
				group: 'report',
				updatedAt: r.updatedAt
			}))
	];
	return {
		entries,
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name })),
		canDesign: can('dashboard:read'),
		canDesignReports: can('report:manage')
	};
};

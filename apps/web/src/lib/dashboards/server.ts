import type { RequestEvent } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** The organization a page works in: `?org=` when given, else the top one you can see. */
export async function homeOrg(event: RequestEvent): Promise<string | null> {
	const asked = event.url.searchParams.get('org');
	if (asked) return asked;
	const { data } = await api(event).GET('/api/v1/orgs');
	const orgs = data ?? [];
	return orgs.find((o) => !orgs.some((p) => p.id === o.parentId))?.id ?? null;
}

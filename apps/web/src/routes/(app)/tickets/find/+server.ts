import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/**
 * Tickets you can see whose number or title matches `q` (any state, of
 * `org` if given), for TicketSearchField.
 */
export const GET: RequestHandler = async (event) => {
	const q = event.url.searchParams.get('q')?.trim() ?? '';
	if (!q) return json([]);
	const orgId = event.url.searchParams.get('org') || undefined;
	const state = event.url.searchParams.get('state') || 'all';
	const { data } = await api(event).GET('/api/v1/tickets', {
		params: { query: { search: q, orgId, state, limit: 10 } }
	});
	const found = (data?.items ?? []).map((t) => ({
		id: t.id,
		label: `${t.reference} ${t.title}`,
		detail: `${t.orgName} · ${t.statusName}`
	}));
	return json(found, { headers: { 'cache-control': 'private, no-store' } });
};

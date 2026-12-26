import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Contacts of `org` and below whose name, email or company matches `q`, for ContactPicker. */
export const GET: RequestHandler = async (event) => {
	const orgId = event.url.searchParams.get('org') ?? '';
	if (!orgId) return json([]);
	const q = event.url.searchParams.get('q')?.trim() || undefined;
	const { data } = await api(event).GET('/api/v1/marketing/contacts', {
		params: { query: { orgId, q, limit: 25 } }
	});
	const found = (data ?? []).map((c) => ({
		id: c.contactId,
		name: c.name,
		detail: [c.email ?? 'No email', c.orgName].join(' · ')
	}));
	return json(found, { headers: { 'cache-control': 'private, no-store' } });
};

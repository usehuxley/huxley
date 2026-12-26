import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** A UUID from the query, or undefined (a bad one is ignored). */
function uuidParam(params: URLSearchParams, name: string): string | undefined {
	const value = params.get(name)?.trim();
	return value && UUID.test(value) ? value : undefined;
}

export const load: PageServerLoad = async (event) => {
	const search = event.url.searchParams;
	const cursor = search.get('cursor') ?? undefined;
	const action = search.get('action')?.trim() || undefined;
	// Done while impersonating (ADR-144): all of it, one impersonation's, or
	// what was done on someone's behalf.
	const impersonated = search.get('impersonated') === '1';
	const impersonationId = uuidParam(search, 'impersonationId');
	const onBehalfOf = uuidParam(search, 'onBehalfOf');
	const { data, response } = await api(event).GET('/api/v1/audit', {
		params: {
			query: {
				cursor,
				action,
				limit: 50,
				impersonated: impersonated || undefined,
				impersonationId,
				onBehalfOf
			}
		}
	});
	if (response.status === 403) error(403, 'You do not have access to the audit log.');
	if (!data) error(503, 'Could not load the audit log.');
	return {
		page: data,
		action: action ?? '',
		impersonated,
		impersonationId: impersonationId ?? null,
		onBehalfOf: onBehalfOf ?? null
	};
};

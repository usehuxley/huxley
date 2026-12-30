import { json } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { RequestHandler } from './$types';

/**
 * How the setup wizard's Restore From Backup goes, without its details:
 * the page waits on this while Huxley restarts after one (sc-428).
 * `unreachable` while the API is down.
 */
export const GET: RequestHandler = async (event) => {
	try {
		const { data } = await api(event).GET('/api/v1/setup/restore/state');
		return json({ status: data?.status ?? 'unreachable' });
	} catch {
		return json({ status: 'unreachable' });
	}
};

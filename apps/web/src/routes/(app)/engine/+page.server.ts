import { error } from '@sveltejs/kit';
import { parseRange } from '#lib/runs/format.ts';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const range = parseRange(event.url.searchParams.get('range'));
	const query = { params: { query: { range } } };
	const [stats, failures, queue] = await Promise.all([
		client.GET('/api/v1/runs/stats', query),
		client.GET('/api/v1/runs/failures', query),
		// Whether workers keep up (sc-394); the page does without it.
		client.GET('/api/v1/jobs/queue').catch(() => ({ data: undefined }))
	]);
	if (!stats.data || !failures.data) error(503, 'Could not load the engine’s numbers.');
	return {
		range,
		stats: stats.data,
		failures: failures.data.groups.slice(0, 6),
		queue: queue.data ?? null
	};
};

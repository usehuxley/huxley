import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** The buckets (or containers) a storage integration's connection can see
 * from `orgId`, for the storage steps' picker (sc-306): `{ buckets }`, or
 * `{ buckets: [], message }` when the service won't list them. */
export const GET: RequestHandler = async (event) => {
	const query = event.url.searchParams;
	const connection = query.get('connection');
	const { data, error } = await api(event).GET('/api/v1/integrations/storage/buckets', {
		params: {
			query: {
				orgId: query.get('orgId') ?? '',
				storage: query.get('storage') ?? '',
				...(connection ? { connection } : {})
			}
		}
	});
	if (data) return json({ buckets: data.buckets, message: null });
	return json({ buckets: [], message: problemMessage(error, 'Couldn’t list them.') });
};

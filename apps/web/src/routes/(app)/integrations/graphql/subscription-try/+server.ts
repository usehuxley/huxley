import { json, type RequestHandler } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

type TryRequest = components['schemas']['SubscriptionTryRequest'];

/** Tries a GraphQL subscription step from the editor (sc-392): at most 10
 * events and 15 seconds, through the connection the workflow's
 * organization would use. `{ result }`, or `{ result: null, message }`
 * when the server refused the request itself. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json()) as TryRequest;
	const { data, error } = await api(event).POST('/api/v1/integrations/graphql/subscription-try', {
		body
	});
	const headers = { 'cache-control': 'no-store' };
	if (data) return json({ result: data, message: null }, { headers });
	return json(
		{ result: null, message: problemMessage(error, 'Couldn’t try the subscription.') },
		{ headers }
	);
};

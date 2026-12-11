import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/**
 * The project's Assistant tab: the caller's conversations about this
 * project, the open one (`?conversation=`), and whether the assistant can
 * answer at the project's organization (`?org=`): `ready`, `no-provider`
 * or `no-access` (no `ai:use` there).
 */
export const GET: RequestHandler = async (event) => {
	const client = api(event);
	const projectId = event.params.id ?? '';
	const orgId = event.url.searchParams.get('org') ?? '';
	const id = event.url.searchParams.get('conversation');
	const [list, availability, open] = await Promise.all([
		client.GET('/api/v1/assistant/conversations', {
			params: { query: { contextKind: 'engine_project', contextId: projectId } }
		}),
		client.GET('/api/v1/assistant/availability', { params: { query: { orgId } } }),
		id
			? client.GET('/api/v1/assistant/conversations/{id}', { params: { path: { id } } })
			: Promise.resolve(null)
	]);
	const status = availability.data
		? availability.data.provider
			? 'ready'
			: 'no-provider'
		: availability.response.status === 403
			? 'no-access'
			: 'ready';
	const conversation =
		open?.data && open.data.context?.kind === 'engine_project' && open.data.context.id === projectId
			? open.data
			: null;
	return json({ conversations: list.data ?? [], conversation, status });
};

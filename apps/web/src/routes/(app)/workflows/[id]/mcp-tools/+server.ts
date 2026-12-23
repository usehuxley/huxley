import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** An MCP server's tools, as a workflow in `orgId` would call them (for
 * the editor's Call an MCP tool step): as last listed, or listed now with
 * `refresh=true`. */
export const GET: RequestHandler = async (event) => {
	const query = event.url.searchParams;
	const { data, error: problem } = await api(event).GET('/api/v1/integrations/mcp/tools', {
		params: {
			query: {
				orgId: query.get('orgId') ?? '',
				server: query.get('server') ?? '',
				connection: query.get('connection') || undefined,
				refresh: query.get('refresh') === 'true'
			}
		}
	});
	if (!data) {
		return json({ tools: [], error: problemMessage(problem, 'Could not list the tools.') });
	}
	return json({
		tools: data.tools,
		fetchedAt: data.fetchedAt ?? null,
		connectionKey: data.connectionKey
	});
};

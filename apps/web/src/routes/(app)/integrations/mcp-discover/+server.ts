import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** How an MCP server's connections sign in, found from its metadata
 * (ADR-141), for Add MCP Server's Find Sign-In button. */
export const POST: RequestHandler = async (event) => {
	const body = (await event.request.json().catch(() => ({}))) as { orgId?: unknown; url?: unknown };
	const orgId = typeof body.orgId === 'string' ? body.orgId : '';
	const url = typeof body.url === 'string' ? body.url.trim() : '';
	if (!orgId || !url) return json({ error: 'Give the server URL first.' });
	const { data, error: problem } = await api(event).POST('/api/v1/integrations/mcp/discover', {
		body: { orgId, url }
	});
	if (!data) {
		return json({ error: problemMessage(problem, 'Could not find how the server signs in.') });
	}
	return json(data);
};

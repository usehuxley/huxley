import type { RequestEvent } from '@sveltejs/kit';
import { profileOf } from '#lib/integrations/connections.ts';
import { api } from './api.ts';

/** What a connection's Route picker offers (ADR-151, ADR-162). */
export interface RouteChoices {
	devices: { deviceId: string; hostname: string; connected: boolean }[];
	sites: { siteId: string; name: string }[];
}

/**
 * The Huxley Agent devices with tunnels and the sites with agents the
 * person can see (`agent:read`), for a database's or GraphQL API's
 * connections; nothing for other integrations, or when agents are off.
 * Saving checks the route again.
 */
export async function routeChoices(
	event: RequestEvent,
	definition: Parameters<typeof profileOf>[0]
): Promise<RouteChoices> {
	const profile = profileOf(definition);
	if (!profile?.engine && !profile?.graphql) return { devices: [], sites: [] };
	const client = api(event);
	const [tunnels, sites] = await Promise.all([
		client.GET('/api/v1/agents/tunnels'),
		client.GET('/api/v1/agents/sites')
	]);
	return {
		devices: (tunnels.data ?? []).map((t) => ({
			deviceId: t.deviceId,
			hostname: t.hostname,
			connected: t.connected
		})),
		sites: (sites.data ?? []).map((s) => ({ siteId: s.siteId, name: s.name }))
	};
}

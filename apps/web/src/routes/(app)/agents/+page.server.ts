import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [devices, orgs] = await Promise.all([
		client.GET('/api/v1/agents/devices'),
		client.GET('/api/v1/orgs')
	]);
	// 404 means agents are off (agents.enabled).
	if (devices.response.status === 404) return { enabled: false as const, devices: [], orgs: [] };
	if (devices.response.status === 403) error(403, 'You do not have access to the Huxley agent.');
	if (!devices.data) error(503, 'Could not load devices.');
	return {
		enabled: true as const,
		devices: devices.data,
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name }))
	};
};

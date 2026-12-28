import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const [device, inventory, tasks, orgs] = await Promise.all([
		client.GET('/api/v1/agents/devices/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/agents/devices/{id}/inventory', { params: { path: { id } } }),
		client.GET('/api/v1/agents/tasks', { params: { query: { deviceId: id, limit: 25 } } }),
		client.GET('/api/v1/orgs')
	]);
	if (device.response.status === 404) error(404, 'No such device.');
	if (device.response.status === 403) error(403, 'You do not have access to this device.');
	if (!device.data) error(503, 'Could not load the device.');
	// Network discovery (ADR-158): what the device's own config allows, from
	// its heartbeat, and its latest scans.
	const { user } = await event.parent();
	const seesDiscovery =
		user.activeModules.includes('cmdb') && user.grantedPermissions.includes('discovery:read');
	const [collectors, scans] = seesDiscovery
		? await Promise.all([
				client.GET('/api/v1/discovery/collectors', {
					params: { query: { orgId: device.data.orgId } }
				}),
				client.GET('/api/v1/discovery/scans', { params: { query: { deviceId: id, limit: 5 } } })
			])
		: [{ data: undefined }, { data: undefined }];
	const collector = collectors.data?.find((c) => c.deviceId === id) ?? null;
	return {
		discovery: collector ? { collector, scans: scans.data ?? [] } : null,
		device: device.data,
		// None until the device first reports one.
		inventory: inventory.data ?? null,
		tasks: tasks.data ?? [],
		orgName: (orgs.data ?? []).find((o) => o.id === device.data.orgId)?.name ?? null
	};
};

export const actions: Actions = {
	approve: async (event) => {
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/devices/{id}/approve', {
			params: { path: { id: event.params.id } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not approve it.') });
		}
		return {
			message: `Approved ${data.hostname}. It gets its certificate when it next checks in.`
		};
	},
	revoke: async (event) => {
		const reason = formString(await event.request.formData(), 'reason').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/devices/{id}/revoke', {
			params: { path: { id: event.params.id } },
			body: { reason: reason === '' ? null : reason }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not revoke it.') });
		}
		return { message: `Revoked ${data.hostname}. It's cut off on its next call.` };
	}
};

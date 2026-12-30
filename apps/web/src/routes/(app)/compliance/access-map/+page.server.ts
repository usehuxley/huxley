import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import { edgeBody, mapOrgs, nodeBody } from '#lib/compliance/access-form.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const orgs = await mapOrgs(client);
	const orgId = event.url.searchParams.get('org') || orgs[0]?.value;
	if (!orgId) error(404, 'There are no organizations to map.');
	const map = await client.GET('/api/v1/grc/access-map', { params: { query: { orgId } } });
	if (!map.data) error(map.response.status === 404 ? 404 : 503, 'Could not load the access map.');
	return {
		map: map.data,
		orgs,
		orgId,
		orgName: orgs.find((o) => o.value === orgId)?.label ?? 'Organization',
		canManage: user.grantedPermissions.includes('risk:manage'),
		me: user.id
	};
};

export const actions: Actions = {
	import: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/access-map/import', {
			body: { orgId: formString(form, 'orgId') }
		});
		if (!data) return failed(response.status, problem, 'Could not import.');
		const changed = data.nodesAdded + data.edgesAdded;
		const own =
			changed > 0
				? `Imported ${data.nodesAdded} new nodes and ${data.edgesAdded} new edges.`
				: `Up to date: ${data.nodesUpdated} nodes refreshed.`;
		// Identity providers read through the organization's connections (ADR-161).
		const providers = data.providers.map((p) => {
			const name = `${p.provider === 'entra' ? 'Entra ID' : 'Google Workspace'} (${p.connectionName})`;
			if (!p.synced) return `${name} couldn't be read: ${p.warnings[0] ?? 'the call failed'}`;
			const gone = p.nodesRemoved + p.nodesDisabled;
			// A licence the tenant lacks, e.g. Entra ID P2 for PIM (sc-435).
			const licence = p.licenceNeeded ? ` ${p.licenceNeeded}.` : '';
			return `${name}: ${p.apps} apps, ${p.identities} users, groups and roles, ${p.nodesAdded} new${gone > 0 ? `, ${gone} gone` : ''}.${licence}`;
		});
		return { message: [own, ...providers].join(' ') };
	},
	createNode: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/access-nodes', {
			body: nodeBody(form)
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		redirect(303, `/compliance/access-map/${data.id}`);
	},
	createEdge: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/access-edges', {
			body: edgeBody(form)
		});
		if (!data) return failed(response.status, problem, 'Could not add it.');
		return { message: 'Edge added.' };
	}
};

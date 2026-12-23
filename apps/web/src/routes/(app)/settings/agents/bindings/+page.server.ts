import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

/** Secret bindings for an organization's devices and its clients'. */
export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const { user } = await event.parent();
	const orgs = (await client.GET('/api/v1/orgs')).data ?? [];
	const providers = orgs.filter((o) => o.kind === 'provider');
	const orgId = event.url.searchParams.get('orgId') || providers[0]?.id || orgs[0]?.id || '';
	const bindings = orgId
		? await client.GET('/api/v1/agents/bindings', {
				params: { query: { orgId, includeRevoked: true } }
			})
		: null;
	if (bindings?.response.status === 404) error(404, 'The Huxley Agent is off.');
	if (bindings?.response.status === 403) error(403, 'You do not have access to the Huxley Agent.');
	// The provider above the organization shown, whose policy lists the
	// approvers.
	const byId = new Map(orgs.map((o) => [o.id, o]));
	let provider = byId.get(orgId);
	while (provider && provider.kind !== 'provider' && provider.parentId) {
		provider = byId.get(provider.parentId);
	}
	const canApprove = user.grantedPermissions.includes('agent:approve');
	const [scripts, vaultItems, approvers] = await Promise.all([
		client.GET('/api/v1/scripts').then((r) => r.data ?? []),
		canApprove && user.activeModules.includes('vault')
			? client.GET('/api/v1/vault/items').then((r) => r.data ?? [])
			: Promise.resolve([]),
		provider
			? client
					.GET('/api/v1/agents/approvers', { params: { query: { orgId: provider.id } } })
					.then((r) => r.data ?? [])
			: Promise.resolve([])
	]);
	// Bindings are for the organization shown or a client below it.
	const below = (id: string): boolean => {
		for (let o = byId.get(id); o; o = o.parentId ? byId.get(o.parentId) : undefined) {
			if (o.id === orgId) return true;
		}
		return false;
	};
	return {
		orgId,
		providerOrgId: provider?.id ?? null,
		orgs: orgs.map((o) => ({ id: o.id, name: o.name })),
		bindOrgs: orgs.filter((o) => below(o.id)).map((o) => ({ id: o.id, name: o.name })),
		bindings: bindings?.data ?? [],
		scripts: scripts
			.filter((s) => (s.boundSecrets ?? []).length > 0 && !s.archived)
			.map((s) => ({ id: s.id, name: s.name, slots: s.boundSecrets ?? [] })),
		vaultItems: vaultItems
			.filter((i) => i.hasSecret)
			.map((i) => ({ id: i.id, name: i.name, orgId: i.orgId, orgName: i.orgName })),
		canApprove,
		myApproverId: approvers.find((a) => a.userId === user.id && !a.revokedAt)?.id ?? null
	};
};

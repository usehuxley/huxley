// The access map's node and edge forms, as API bodies (ADR-160).
import { formString } from '#lib/forms.ts';
import type { api } from '#lib/server/api.ts';
import type { components } from '@usehuxley/api-client';
import { scopeList } from './access.ts';

type S = components['schemas'];
export type NodeBody = S['AccessNodeInput'];
export type EdgeBody = S['AccessEdgeInput'];

const opt = <T extends string>(form: FormData, k: string) =>
	(formString(form, k) || null) as T | null;
const num = (form: FormData, k: string) => {
	const v = formString(form, k).trim();
	return v ? Number(v) : null;
};

/** A node from the node form (`NodeFields.svelte`). */
export function nodeBody(form: FormData): NodeBody {
	return {
		orgId: formString(form, 'orgId'),
		kind: formString(form, 'kind') as S['AccessNodeKind'],
		name: formString(form, 'name'),
		description: formString(form, 'description') || null,
		authMechanism: opt<S['AccessAuthMechanism']>(form, 'authMechanism'),
		privilege: opt<S['AccessPrivilege']>(form, 'privilege'),
		grantedScopes: scopeList(formString(form, 'grantedScopes')),
		usedScopes: scopeList(formString(form, 'usedScopes')),
		tenancy: opt<S['AccessTenancy']>(form, 'tenancy'),
		credentialStorage: opt<S['AccessCredentialStorage']>(form, 'credentialStorage'),
		credentialLifetimeDays: num(form, 'credentialLifetimeDays'),
		rotationDays: num(form, 'rotationDays'),
		lastRotatedOn: formString(form, 'lastRotatedOn') || null,
		credentialExpiresOn: formString(form, 'credentialExpiresOn') || null,
		mfa: opt<S['AccessMfa']>(form, 'mfa'),
		adminConsent: form.get('adminConsent') === 'on',
		dataClassification: opt<S['AccessDataClassification']>(form, 'dataClassification'),
		criticality: opt<S['AccessCriticality']>(form, 'criticality'),
		internetExposed: form.get('internetExposed') === 'on',
		ownerId: formString(form, 'ownerId') || null,
		vendorId: formString(form, 'vendorId') || null,
		assetId: formString(form, 'assetId') || null,
		status: opt<S['AccessNodeStatus']>(form, 'status'),
		notes: formString(form, 'notes') || null
	};
}

/** An edge from the edge form. */
export function edgeBody(form: FormData): EdgeBody {
	return {
		orgId: formString(form, 'orgId'),
		fromNode: formString(form, 'fromNode'),
		toNode: formString(form, 'toNode'),
		kind: formString(form, 'kind') as S['AccessEdgeKind'],
		privilege: opt<S['AccessPrivilege']>(form, 'privilege'),
		scopes: scopeList(formString(form, 'scopes')),
		usedScopes: scopeList(formString(form, 'usedScopes')),
		notes: formString(form, 'notes') || null
	};
}

/** The organizations a map can be of: your MSP first, then clients. */
export async function mapOrgs(client: ReturnType<typeof api>) {
	const orgs = (await client.GET('/api/v1/orgs')).data ?? [];
	return [
		...orgs
			.filter((o) => o.kind === 'provider')
			.map((o) => ({ value: o.id, label: `${o.name} (your MSP)` })),
		...orgs
			.filter((o) => o.kind === 'client')
			.sort((a, b) => a.name.localeCompare(b.name))
			.map((o) => ({ value: o.id, label: o.name }))
	];
}

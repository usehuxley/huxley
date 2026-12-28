import { error, fail } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import type { Actions, PageServerLoad } from './$types';

type AgreementInput = components['schemas']['AgreementInput'];

/** Every agreement you can see, across organizations; search and status from the address. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('contracts')) error(404, 'Agreements are turned off.');
	if (!user.grantedPermissions.includes('agreement:read')) error(403, 'You can’t see agreements.');
	const client = api(event);
	const params = event.url.searchParams;
	const q = (params.get('q') ?? '').trim();
	const status = params.get('status') ?? '';
	const has = (permission: string) => user.grantedPermissions.includes(permission);
	const on = (module: string) => user.activeModules.includes(module);
	// Adding one needs what the organization's Agreements tab loads for its form.
	const canManage = has('agreement:manage');
	const none = Promise.resolve({ data: undefined });
	const [agreements, orgs, workTypes, assetTypes, products, slaPolicies] = await Promise.all([
		client.GET('/api/v1/agreements'),
		client.GET('/api/v1/orgs'),
		canManage ? client.GET('/api/v1/work-types') : none,
		canManage && on('cmdb') ? client.GET('/api/v1/asset-types') : none,
		canManage && has('catalog:read')
			? client.GET('/api/v1/catalog/products', { params: { query: { active: true } } })
			: none,
		canManage && on('servicedesk') ? client.GET('/api/v1/servicedesk/sla-policies') : none
	]);
	if (!agreements.data)
		error(agreements.response.status === 403 ? 403 : 503, 'Could not load agreements.');
	const providers = new Set(
		(orgs.data ?? []).filter((o) => o.kind === 'provider').map((o) => o.id)
	);
	const words = q.toLowerCase();
	const shown = agreements.data.filter(
		(a) =>
			(status === 'all' ? true : status ? a.status === status : a.status !== 'cancelled') &&
			(!words || a.name.toLowerCase().includes(words) || a.orgName.toLowerCase().includes(words))
	);
	return {
		setup: await modulePacks(event, 'contracts'),
		agreements: shown.map((a) => ({
			id: a.id,
			name: a.name,
			kind: a.kind,
			status: a.status,
			orgId: a.orgId,
			orgName: a.orgName,
			provider: providers.has(a.orgId),
			startsOn: a.startsOn,
			endsOn: a.endsOn ?? null,
			autoRenew: a.autoRenew
		})),
		total: agreements.data.length,
		filters: { q, status },
		canManage,
		// Who a new agreement can be for: active clients and providers, the top one first.
		orgs: canManage
			? (orgs.data ?? [])
					.filter((o) => o.status === 'active')
					.sort(
						(a, b) => (a.parentId ? 1 : 0) - (b.parentId ? 1 : 0) || a.name.localeCompare(b.name)
					)
					.map((o) => ({ id: o.id, name: o.name }))
			: [],
		workTypes: workTypes.data ?? [],
		assetTypes: (assetTypes.data ?? []).filter((t) => !t.archived),
		products: (products.data ?? []).filter((p) => p.kind !== 'bundle'),
		slaPolicies: (slaPolicies.data ?? []).map((p) => ({ id: p.id, name: p.name }))
	};
};

export const actions: Actions = {
	installModulePack,
	/** A new agreement for the organization chosen in the dialog. */
	create: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		if (!orgId) {
			return fail(400, {
				agreement: { errors: { orgId: 'Choose who it’s for.' }, message: 'Choose who it’s for.' }
			});
		}
		let body: AgreementInput;
		try {
			body = JSON.parse(formString(form, 'agreement')) as AgreementInput;
		} catch {
			return fail(400, { agreement: { errors: {}, message: 'The agreement could not be read.' } });
		}
		const result = await api(event).POST('/api/v1/agreements', {
			body: { orgId, agreement: body }
		});
		if (!result.data) {
			return fail(result.response.status, {
				agreement: {
					errors: fieldErrors(result.error),
					message: problemMessage(result.error, 'Could not add the agreement.')
				}
			});
		}
		return { agreement: { saved: 'Agreement added.' } };
	}
};

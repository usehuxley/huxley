import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { picklist } from '#lib/picklists/server.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type Treatment = components['schemas']['Treatment'];
type RiskStatus = components['schemas']['RiskStatus'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const id = event.params.id;
	const risk = await client.GET('/api/v1/grc/risks/{id}', { params: { path: { id } } });
	if (!risk.data) error(risk.response.status === 404 ? 404 : 503, 'No such risk.');
	const orgId = risk.data.orgId;
	const has = (m: string, p: string) =>
		user.activeModules.includes(m) && user.grantedPermissions.includes(p);
	const [matrices, acceptances, controls, programs, contacts, assets, vendors, categories] =
		await Promise.all([
			client.GET('/api/v1/grc/risk-matrices'),
			client.GET('/api/v1/grc/risks/{id}/acceptances', { params: { path: { id } } }),
			client.GET('/api/v1/grc/controls'),
			client.GET('/api/v1/grc/programs', { params: { query: { orgId } } }),
			has('crm', 'crm:read')
				? client.GET('/api/v1/orgs/{id}/contacts', { params: { path: { id: orgId } } })
				: Promise.resolve({ data: undefined }),
			has('cmdb', 'asset:read')
				? client.GET('/api/v1/assets', { params: { query: { orgId, limit: 500 } } })
				: Promise.resolve({ data: undefined }),
			client.GET('/api/v1/grc/vendors', { params: { query: { orgId } } }),
			picklist(event, 'risk-categories')
		]);
	return {
		risk: risk.data,
		matrix: (matrices.data ?? []).find((m) => m.id === risk.data.matrixId),
		acceptances: acceptances.data ?? [],
		controls: (controls.data ?? []).filter((c) => c.active),
		programs: (programs.data ?? []).map((p) => ({ value: p.id, label: p.name })),
		vendors: (vendors.data ?? []).map((v) => ({ value: v.id, label: v.name })),
		categories,
		contacts: (contacts.data?.items ?? []).map((c) => ({
			value: c.id,
			label: `${c.firstName} ${c.lastName}`.trim() || (c.email ?? 'Contact')
		})),
		assets: (assets.data?.items ?? []).map((a) => ({ value: a.id, label: a.name })),
		canManage: user.grantedPermissions.includes('risk:manage'),
		me: user.id
	};
};

const num = (form: FormData, k: string) => {
	const v = formString(form, k).trim();
	return v ? Number(v) : null;
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const treatment = formString(form, 'treatment');
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/risks/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				orgId: formString(form, 'orgId'),
				programId: formString(form, 'programId') || null,
				vendorId: formString(form, 'vendorId') || null,
				title: formString(form, 'title'),
				description: formString(form, 'description') || null,
				category: formString(form, 'category') || null,
				ownerId: formString(form, 'ownerId') || null,
				inherentLikelihood: Number(formString(form, 'inherentLikelihood')),
				inherentImpact: Number(formString(form, 'inherentImpact')),
				residualLikelihood: num(form, 'residualLikelihood'),
				residualImpact: num(form, 'residualImpact'),
				treatment: treatment ? (treatment as Treatment) : null,
				treatmentPlan: formString(form, 'treatmentPlan') || null,
				transferredTo: formString(form, 'transferredTo') || null,
				status: formString(form, 'status') as RiskStatus,
				reviewIntervalDays: num(form, 'reviewIntervalDays'),
				annualLossLow: formString(form, 'annualLossLow') || null,
				annualLossHigh: formString(form, 'annualLossHigh') || null,
				controlIds: form.getAll('controlIds').map(String),
				assetIds: form.getAll('assetIds').map(String),
				version: Number(formString(form, 'version'))
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	review: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/grc/risks/{id}/review', {
			params: { path: { id: event.params.id } },
			body: { note: formString(form, 'note') || null }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not record it.');
		return { message: 'Reviewed.' };
	},
	requestAcceptance: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/risks/{id}/acceptances',
			{
				params: { path: { id: event.params.id } },
				body: {
					contactId: formString(form, 'contactId'),
					statement: formString(form, 'statement'),
					expiresOn: formString(form, 'expiresOn')
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not ask.');
		return { message: 'Asked. They decide in their portal.' };
	},
	withdraw: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/risk-acceptances/{id}/withdraw',
			{ params: { path: { id: formString(form, 'acceptanceId') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not withdraw it.');
		return { message: 'Withdrawn.' };
	},
	remove: async (event) => {
		const { error: problem, response } = await api(event).DELETE('/api/v1/grc/risks/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		redirect(303, '/compliance/risks');
	}
};

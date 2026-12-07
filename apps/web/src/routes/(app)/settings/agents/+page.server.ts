import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [devices, tokens, orgs] = await Promise.all([
		client.GET('/api/v1/agents/devices'),
		client.GET('/api/v1/agents/tokens'),
		client.GET('/api/v1/orgs')
	]);
	// 404 means agents are off (agents.enabled).
	if (devices.response.status === 404) {
		return { enabled: false as const, devices: [], tokens: [], orgs: [], approvers: [] };
	}
	if (devices.response.status === 403) error(403, 'You do not have access to the Huxley agent.');
	if (!devices.data || !tokens.data) error(503, 'Could not load the Huxley agent.');
	// Approvers belong to provider organizations (their policy lists them).
	const providers = (orgs.data ?? []).filter((o) => o.kind === 'provider');
	const approvers = await Promise.all(
		providers.map(async (p) => ({
			orgId: p.id,
			name: p.name,
			approvers:
				(await client.GET('/api/v1/agents/approvers', { params: { query: { orgId: p.id } } }))
					.data ?? [],
			// What the next policy draft proposes (provider admins only).
			rules:
				(await client.GET('/api/v1/agents/policy-rules', { params: { query: { orgId: p.id } } }))
					.data ?? null
		}))
	);
	return {
		enabled: true as const,
		devices: devices.data,
		tokens: tokens.data,
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name })),
		approvers
	};
};

function optionalInt(form: FormData, name: string): number | null {
	const raw = formString(form, name).trim();
	return raw === '' ? null : Number.parseInt(raw, 10);
}

export const actions: Actions = {
	createToken: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const pattern = formString(form, 'hostnamePattern').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/tokens', {
			body: {
				orgId,
				name: formString(form, 'name').trim(),
				expiresInDays: optionalInt(form, 'expiresInDays') ?? 7,
				maxUses: optionalInt(form, 'maxUses') ?? 1,
				autoApproveMax: optionalInt(form, 'autoApproveMax'),
				hostnamePattern: pattern === '' ? null : pattern
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not create it.') });
		}
		return { created: data };
	},
	revokeToken: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/tokens/{id}/revoke', { params: { path: { id } } });
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not revoke it.') });
		}
		return { message: `Revoked the token ${data.name}.` };
	},
	approve: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/devices/{id}/approve', { params: { path: { id } } });
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not approve it.') });
		}
		return {
			message: `Approved ${data.hostname}. It gets its certificate when it next checks in.`
		};
	},
	setRules: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const adhocEnabled = formString(form, 'adhocEnabled') === 'on';
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/agents/policy-rules', {
			body: { orgId, rules: { adhocEnabled } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return {
			message: `Ad-hoc scripts are ${data.adhocEnabled ? 'on' : 'off'} in the next policy draft. Devices follow once the org root signs it and it's uploaded.`
		};
	},
	revokeApprover: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/approvers/{id}/revoke', { params: { path: { id } } });
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not revoke it.') });
		}
		return { message: `Revoked the approver key ${data.name}.` };
	},
	revoke: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const reason = formString(form, 'reason').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/devices/{id}/revoke', {
			params: { path: { id } },
			body: { reason: reason === '' ? null : reason }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not revoke it.') });
		}
		return { message: `Revoked ${data.hostname}.` };
	}
};

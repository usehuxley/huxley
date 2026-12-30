import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [
		devices,
		tokens,
		orgs,
		scripts,
		relays,
		relayLists,
		siteRelayLists,
		sites,
		tunnels,
		tunnelAllowlists
	] = await Promise.all([
		client.GET('/api/v1/agents/devices'),
		client.GET('/api/v1/agents/tokens'),
		client.GET('/api/v1/orgs'),
		client.GET('/api/v1/scripts'),
		client.GET('/api/v1/agents/relays'),
		client.GET('/api/v1/agents/relay-lists'),
		client.GET('/api/v1/agents/site-relay-lists'),
		client.GET('/api/v1/agents/sites'),
		// Tunnels through devices, for databases and GraphQL APIs (ADR-151, ADR-162).
		client.GET('/api/v1/agents/tunnels'),
		client.GET('/api/v1/agents/tunnels/allowlists')
	]);
	// 404 means agents are off (agents.enabled).
	if (devices.response.status === 404) {
		return {
			enabled: false as const,
			devices: [],
			tokens: [],
			relays: [],
			relayLists: [],
			siteRelayLists: [],
			sites: [],
			tunnels: [],
			tunnelAllowlists: [],
			orgs: [],
			approvers: [],
			scripts: []
		};
	}
	if (devices.response.status === 403) error(403, 'You do not have access to the Huxley Agent.');
	if (!devices.data || !tokens.data) error(503, 'Could not load the Huxley Agent.');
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
					.data ?? null,
			// The signing root (agent:read) and the signed policy's version
			// (agent:manage: the policy endpoint is for the people who sign it).
			root:
				(await client.GET('/api/v1/agents/root', { params: { query: { orgId: p.id } } })).data ??
				null,
			policyVersion: await policyVersion(client, p.id),
			// The update rollout and the versions devices run (agent:read).
			updates:
				(await client.GET('/api/v1/agents/updates', { params: { query: { orgId: p.id } } })).data ??
				null
		}))
	);
	return {
		enabled: true as const,
		devices: devices.data,
		tokens: tokens.data,
		relays: relays.data ?? [],
		relayLists: relayLists.data ?? [],
		siteRelayLists: siteRelayLists.data ?? [],
		sites: sites.data ?? [],
		tunnels: tunnels.data ?? [],
		tunnelAllowlists: tunnelAllowlists.data ?? [],
		orgs: (orgs.data ?? []).map((o) => ({ id: o.id, name: o.name, parentId: o.parentId ?? null })),
		approvers,
		// Published scripts, for which ones need approvals from the CLI.
		scripts: (scripts.data ?? [])
			.filter((s) => s.currentVersion !== null && s.currentVersion !== undefined && !s.archived)
			.map((s) => ({ id: s.id, name: s.name, orgId: s.orgId }))
	};
};

/** The version of the provider's signed policy: `undefined` when the
 * caller can't see the policy, `null` before the first one. */
async function policyVersion(
	client: ReturnType<typeof api>,
	orgId: string
): Promise<number | null | undefined> {
	const { data } = await client.GET('/api/v1/agents/policy', { params: { query: { orgId } } });
	return data ? (data.currentVersion ?? null) : undefined;
}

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
				maxUses: optionalInt(form, 'maxUses') ?? 10,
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
	setRules: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		// Every rule is sent: the API replaces them all.
		const rules = {
			adhocEnabled: formString(form, 'adhocEnabled') === 'on',
			cliOnlyAdhoc: formString(form, 'cliOnlyAdhoc') === 'on',
			discoveryEnabled: formString(form, 'discoveryEnabled') === 'on',
			cliOnlyScripts: form.getAll('cliOnlyScripts').map(String)
		};
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/agents/policy-rules', { body: { orgId, rules } });
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return {
			message:
				"Saved for the next policy draft. Devices follow once the org root signs it and it's uploaded."
		};
	},
	registerRoot: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/root', {
			body: {
				orgId: formString(form, 'orgId'),
				publicKey: formString(form, 'publicKey').trim(),
				custody: formString(form, 'custody')
			}
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not register the root.')
			});
		}
		return {
			message: `Registered the signing root. Check its fingerprint matches what huxley-root printed: ${data.fingerprint}`
		};
	},
	uploadPolicy: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const file = form.get('policy');
		if (!(file instanceof File) || file.size === 0) {
			return fail(400, { message: 'Choose the upload.json file huxley-root sign wrote.' });
		}
		if (file.size > 2 * 1024 * 1024) {
			return fail(400, { message: 'That file is too large to be a signed policy.' });
		}
		let upload: { orgId?: unknown; signed?: unknown };
		try {
			upload = JSON.parse(await file.text()) as typeof upload;
		} catch {
			return fail(400, {
				message: "That file isn't JSON. Choose the upload.json huxley-root wrote."
			});
		}
		if (typeof upload !== 'object' || upload === null || !upload.signed) {
			return fail(400, { message: "That file isn't a signed policy from huxley-root sign." });
		}
		if (upload.orgId !== undefined && upload.orgId !== orgId) {
			return fail(400, { message: 'That policy is for another organization.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/policy', {
			body: { orgId, signed: upload.signed as Record<string, never> }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not upload the policy.')
			});
		}
		return {
			message: `Uploaded policy version ${data.currentVersion ?? ''}. Devices pick it up within five minutes.`
		};
	},
	setUpdates: async (event) => {
		const form = await event.request.formData();
		const pinned = formString(form, 'pinnedVersion').trim();
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/agents/updates', {
			body: {
				orgId: formString(form, 'orgId'),
				canaryPercent: optionalInt(form, 'canaryPercent') ?? 10,
				delayHours: optionalInt(form, 'delayHours') ?? 24,
				paused: formString(form, 'paused') === 'on',
				pinnedVersion: pinned === '' ? null : pinned
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Saved the update settings.' };
	},
	setRelay: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const on = formString(form, 'enabled') === 'true';
		const client = api(event);
		const params = { params: { path: { id } } };
		const {
			data,
			error: problem,
			response
		} = on
			? await client.POST('/api/v1/agents/relays/{id}/enable', params)
			: await client.POST('/api/v1/agents/relays/{id}/disable', params);
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not change it.') });
		}
		return {
			message: on
				? `Switched the relay on ${data.hostname} back on.`
				: `Switched off the relay on ${data.hostname}. It stops forwarding within a minute.`
		};
	},
	setRelayList: async (event) => {
		const form = await event.request.formData();
		// The add form names an organization or a site (sc-288) as one
		// value: `org:<id>` or `site:<id>`.
		const [kind, target] = formString(form, 'target').split(':');
		const siteId = kind === 'site' ? target : formString(form, 'siteId');
		const orgId = kind === 'org' ? target : formString(form, 'orgId');
		const relays = formString(form, 'relays')
			.split(/[\s,]+/)
			.map((r) => r.trim())
			.filter((r) => r !== '');
		if (siteId) {
			const {
				data,
				error: problem,
				response
			} = await api(event).PUT('/api/v1/agents/site-relay-lists/{site_id}', {
				params: { path: { site_id: siteId } },
				body: { relays }
			});
			if (!data) {
				return fail(response.status, {
					message: problemMessage(problem, 'Could not save the relay list.')
				});
			}
			return {
				message: `Saved the relay list for ${data.siteName}. Its devices pick it up at their next check-in, within a minute.`
			};
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/agents/relay-lists/{org_id}', {
			params: { path: { org_id: orgId } },
			body: { relays }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the relay list.')
			});
		}
		return {
			message: `Saved the relay list. Devices pick it up at their next check-in, within a minute.`
		};
	},
	removeRelayList: async (event) => {
		const form = await event.request.formData();
		const siteId = formString(form, 'siteId');
		if (siteId) {
			const { error: problem, response } = await api(event).DELETE(
				'/api/v1/agents/site-relay-lists/{site_id}',
				{ params: { path: { site_id: siteId } } }
			);
			if (!response.ok) {
				return fail(response.status, { message: problemMessage(problem, 'Could not remove it.') });
			}
			return {
				message:
					"Removed the site's relay list. Its devices go back to their organization's list at their next check-in."
			};
		}
		const orgId = formString(form, 'orgId');
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/agents/relay-lists/{org_id}',
			{ params: { path: { org_id: orgId } } }
		);
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not remove it.') });
		}
		return { message: 'Removed the relay list. Devices drop it at their next check-in.' };
	},
	setTunnels: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const on = formString(form, 'enabled') === 'true';
		const client = api(event);
		const params = { params: { path: { id } } };
		const {
			data,
			error: problem,
			response
		} = on
			? await client.POST('/api/v1/agents/devices/{id}/tunnels/enable', params)
			: await client.POST('/api/v1/agents/devices/{id}/tunnels/disable', params);
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not change it.') });
		}
		return {
			message: on
				? `Switched tunnels on ${data.hostname} back on.`
				: `Switched off tunnels on ${data.hostname}. Huxley opens no new ones through it.`
		};
	},
	/** Which organizations below a device's may use its tunnels (ADR-151). */
	setTunnelShares: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const orgIds = form.getAll('orgId').filter((v): v is string => typeof v === 'string' && !!v);
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/agents/devices/{id}/tunnels/shares', {
			params: { path: { id } },
			body: { orgIds }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not change who may use the device.')
			});
		}
		return {
			message:
				"Saved the sharing. Huxley uses it at once; the device does once your signing root signs its organization's next allowlist (drafted for you below)."
		};
	},
	/** A new draft of an organization's pushed tunnel allowlist, for the
	 * signing root to sign offline. Empty lifts the list. */
	draftTunnelAllowlist: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const entries = formString(form, 'allow')
			.split(/[\s,]+/)
			.map((e) => e.trim())
			.filter((e) => e !== '');
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/agents/tunnels/allowlists/{org_id}', {
			params: { path: { org_id: orgId } },
			body: { allow: entries.length ? entries : null }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the draft.')
			});
		}
		return {
			message:
				'Saved the draft. Download it, sign it with huxley-root tunnel-sign, and upload the signed file: devices change nothing until then.'
		};
	},
	uploadTunnelAllowlist: async (event) => {
		const form = await event.request.formData();
		const file = form.get('allowlist');
		if (!(file instanceof File) || file.size === 0) {
			return fail(400, { message: 'Choose the file huxley-root tunnel-sign wrote.' });
		}
		if (file.size > 2 * 1024 * 1024) {
			return fail(400, { message: 'That file is too large to be a signed allowlist.' });
		}
		let upload: { signed?: unknown };
		try {
			upload = JSON.parse(await file.text()) as typeof upload;
		} catch {
			return fail(400, { message: "That file isn't JSON." });
		}
		if (typeof upload !== 'object' || upload === null || !upload.signed) {
			return fail(400, { message: "That file isn't a signed allowlist from huxley-root." });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/tunnels/allowlists', {
			body: { signed: upload.signed as Record<string, never> }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not upload the allowlist.')
			});
		}
		return {
			message: `Uploaded allowlist version ${data.version}. Devices pick it up within a minute.`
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
	}
};

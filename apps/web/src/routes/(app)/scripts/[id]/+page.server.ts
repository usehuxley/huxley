import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { deleteAction } from '#lib/server/archive.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { loadFolders } from '#lib/server/folders.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = { path: { id: event.params.id } };
	const [script, versions, tagging, folders] = await Promise.all([
		client.GET('/api/v1/scripts/{id}', { params }),
		client.GET('/api/v1/scripts/{id}/versions', { params }),
		loadItemTags(event, 'script', event.params.id),
		loadFolders(event, 'script')
	]);
	if (script.response.status === 404) error(404, 'Script not found.');
	if (!script.data) error(503, 'Could not load the script.');
	// ?version=N shows an earlier version, read-only.
	const wanted = Number(event.url.searchParams.get('version'));
	const old =
		wanted && wanted !== script.data.currentVersion
			? (
					await client.GET('/api/v1/scripts/{id}/versions/{version}', {
						params: { path: { id: event.params.id, version: wanted } }
					})
				).data
			: undefined;
	// The Huxley Agent's approvals of the version shown (none while agents
	// are off, or the caller can't see them).
	const shown = old?.version ?? script.data.currentVersion;
	const agentApprovals = shown
		? ((
				await client.GET('/api/v1/agents/approvals/scripts/{script_id}/versions/{version}', {
					params: { path: { script_id: event.params.id, version: shown } }
				})
			).data ?? null)
		: null;
	// Running it on devices (agent:run): the version's parameter schema,
	// devices that can run scripts, and this script's recent runs.
	const { user } = await event.parent();
	const canRun = agentApprovals !== null && user.grantedPermissions.includes('agent:run');
	const [runVersion, devices, runs] = canRun
		? await Promise.all([
				old
					? Promise.resolve(old)
					: client
							.GET('/api/v1/scripts/{id}/versions/{version}', {
								params: { path: { id: event.params.id, version: shown ?? 0 } }
							})
							.then((r) => r.data),
				client.GET('/api/v1/agents/devices').then((r) => r.data ?? []),
				client
					.GET('/api/v1/agents/tasks', {
						params: { query: { scriptId: event.params.id, limit: 20 } }
					})
					.then((r) => r.data ?? [])
			])
		: [null, [], []];
	// Vault items (with a secret) the caller can see: to limit a slot to
	// some of them, to name them in the approvals, and to fill the secrets
	// of a run (the server checks vault:reveal when it runs).
	const slots = runVersion?.secrets ?? [];
	const wantVault =
		user.activeModules.includes('vault') &&
		user.grantedPermissions.includes('vault:read') &&
		(user.grantedPermissions.includes('script:manage') ||
			agentApprovals !== null ||
			slots.length > 0);
	const vaultItems = wantVault
		? ((await client.GET('/api/v1/vault/items')).data ?? [])
				.filter((i) => i.hasSecret)
				.map((i) => ({ id: i.id, name: i.name, orgId: i.orgId, orgName: i.orgName }))
		: [];
	const agentRun = canRun
		? {
				version: shown ?? 0,
				parameters: runVersion?.parameters ?? { type: 'object' },
				secrets: slots,
				vaultItems: slots.length ? vaultItems : [],
				providerOrgId: agentApprovals?.statement.providerOrgId ?? null,
				devices: devices
					.filter((d) => d.status === 'active' && (d.ceiling ?? '').startsWith('scripts'))
					.map((d) => ({ id: d.id, hostname: d.hostname, os: d.os, orgId: d.orgId })),
				runs
			}
		: null;
	// Signed per-client bindings of the version's bound secrets: the
	// organizations whose devices may run it (the script's, and those
	// below), and the bindings for them.
	const boundSlots = agentApprovals?.statement.boundSecrets ?? [];
	const scriptOrg = script.data.orgId;
	const agentBindings = boundSlots.length
		? await (async () => {
				const [list, orgs] = await Promise.all([
					client
						.GET('/api/v1/agents/bindings', {
							params: { query: { scriptId: event.params.id, includeRevoked: true } }
						})
						.then((r) => r.data ?? []),
					client.GET('/api/v1/orgs').then((r) => r.data ?? [])
				]);
				const byId = new Map(orgs.map((o) => [o.id, o]));
				const below = (id: string): boolean => {
					for (let o = byId.get(id); o; o = o.parentId ? byId.get(o.parentId) : undefined) {
						if (o.id === scriptOrg) return true;
					}
					return false;
				};
				return {
					list,
					slots: boundSlots,
					orgs: orgs.filter((o) => below(o.id)).map((o) => ({ id: o.id, name: o.name }))
				};
			})()
		: null;
	return {
		script: script.data,
		agentApprovals,
		agentBindings,
		agentRun,
		vaultItems,
		versions: versions.data ?? [],
		old: old ?? null,
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null }))
	};
};

export const actions: Actions = {
	delete: deleteAction('scripts', '/scripts'),
	tag: itemTagAction('script'),
	save: async (event) => {
		const form = await event.request.formData();
		const source = formString(form, 'source');
		const parametersText = formString(form, 'parameters');
		const secretsText = formString(form, 'secrets') || '[]';
		let parameters: Record<string, unknown>;
		let secrets: {
			name: string;
			description?: string | null;
			allowedItems?: string[];
			bound?: boolean;
		}[];
		try {
			parameters = JSON.parse(parametersText || '{}') as Record<string, unknown>;
			secrets = JSON.parse(secretsText) as typeof secrets;
		} catch {
			return fail(400, {
				source,
				parametersText,
				secretsText,
				message: 'The parameters must be valid JSON.'
			});
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/scripts/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: { source, parameters, secrets, revision: Number(formString(form, 'revision')) }
		});
		if (!data) {
			return fail(response.status, {
				source,
				parametersText,
				secretsText,
				message: problemMessage(problem, 'Could not save the draft.')
			});
		}
		return { message: 'Draft saved.' };
	},
	publish: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/scripts/{id}/publish', {
			params: { path: { id: event.params.id } },
			body: { notes: formString(form, 'notes') || null }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not publish it.') });
		}
		return { message: `Published version ${data.currentVersion}.` };
	},
	// The name and description, at once (not with the next version).
	details: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PATCH('/api/v1/scripts/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				description: formString(form, 'description') || null
			}
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Details saved.' };
	},
	archive: async (event) => {
		await api(event).POST('/api/v1/scripts/{id}/archive', {
			params: { path: { id: event.params.id } }
		});
		return { message: 'Archived. Workflows can no longer use it.' };
	},
	restore: async (event) => {
		await api(event).POST('/api/v1/scripts/{id}/restore', {
			params: { path: { id: event.params.id } }
		});
		return { message: 'Restored.' };
	}
};

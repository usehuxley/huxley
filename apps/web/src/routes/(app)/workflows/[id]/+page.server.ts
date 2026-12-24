import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { deleteAction } from '#lib/server/archive.ts';
import { loadFolders } from '#lib/server/folders.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';
import { fromYaml, toYaml } from '#lib/workflows/yaml.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const id = event.params.id;
	const params = { path: { id } };
	const [workflow, versions, triggers, runs, impact, tagging, folders] = await Promise.all([
		client.GET('/api/v1/workflows/{id}', { params }),
		client.GET('/api/v1/workflows/{id}/versions', { params }),
		client.GET('/api/v1/workflows/{id}/triggers', { params }),
		client.GET('/api/v1/runs', { params: { query: { workflowId: id, limit: 10 } } }),
		client.GET('/api/v1/workflows/{id}/impact', { params }),
		loadItemTags(event, 'workflow', id),
		loadFolders(event, 'workflow')
	]);
	if (workflow.response.status === 404) error(404, 'Workflow not found.');
	if (!workflow.data) error(503, 'Could not load the workflow.');
	const [actions, mcpServers, storages] = await Promise.all([
		client.GET('/api/v1/integrations/actions', {
			params: { query: { orgId: workflow.data.orgId } }
		}),
		client.GET('/api/v1/integrations/mcp/servers', {
			params: { query: { orgId: workflow.data.orgId } }
		}),
		client.GET('/api/v1/integrations/storage/available', {
			params: { query: { orgId: workflow.data.orgId } }
		})
	]);
	// Only those who manage service accounts may pick one to run as.
	const { user } = await event.parent();
	const accounts = user.grantedPermissions.includes('service_account:manage')
		? ((await client.GET('/api/v1/service-accounts')).data ?? [])
		: [];
	// Standing approvals for the Huxley Agent: only for workflows that run
	// scripts on devices, for people who may run them (agent:run).
	const runsScripts = JSON.stringify(workflow.data.draft ?? {}).includes('core.agent.run_script');
	const standing =
		runsScripts && user.grantedPermissions.includes('agent:run')
			? ((
					await client.GET('/api/v1/agents/standing-approvals', {
						params: { query: { workflowId: id } }
					})
				).data ?? null)
			: null;
	// Running scripts on devices: which scripts declare secrets, and vault
	// items (with a secret) to fill them with. Only item IDs go into the
	// workflow; the server checks vault:reveal when it runs.
	const [scriptList, vaultList] = runsScripts
		? await Promise.all([
				client.GET('/api/v1/scripts').then((r) => r.data ?? []),
				client.GET('/api/v1/vault/items').then((r) => r.data ?? [])
			])
		: [[], []];
	const agentScripts = scriptList
		.filter((s) => s.currentVersion && !s.archived)
		.map((s) => ({
			key: s.key,
			secrets: s.secretSlots,
			secretItems: s.secretItems ?? {},
			boundSecrets: s.boundSecrets ?? []
		}));
	const vaultItems = agentScripts.some((s) => s.secrets.length)
		? vaultList
				.filter((i) => i.hasSecret)
				.map((i) => ({ id: i.id, name: i.name, orgName: i.orgName }))
		: [];
	return {
		standing,
		agentScripts,
		vaultItems,
		actions: actions.data ?? [],
		mcpServers: (mcpServers.data ?? []).map((s) => ({
			key: s.key,
			name: s.name,
			description: s.description,
			connections: s.connections.map((c) => ({
				key: c.key,
				name: c.name,
				shared: c.shared,
				status: c.status
			}))
		})),
		storages: (storages.data ?? []).map((s) => ({
			key: s.key,
			name: s.name,
			provider: s.profile.provider,
			bucket: s.profile.bucket,
			connections: s.connections.map((c) => ({
				key: c.key,
				name: c.name,
				shared: c.shared,
				status: c.status
			}))
		})),
		serviceAccounts: accounts
			.filter((a) => a.status === 'active')
			.map((a) => ({ id: a.id, name: a.displayName })),
		workflow: workflow.data,
		yaml: toYaml(workflow.data.draft),
		versions: versions.data ?? [],
		impact: impact.data ?? null,
		triggers: triggers.data ?? [],
		runs: runs.data ?? [],
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null })),
		// Webhooks are served on the same host (the proxy sends /hooks to the API).
		publicUrl: event.url.origin
	};
};

function inputsFrom(form: FormData): { inputs: Record<string, unknown> } | { message: string } {
	const text = formString(form, 'inputs').trim() || '{}';
	try {
		const inputs: unknown = JSON.parse(text);
		if (typeof inputs !== 'object' || inputs === null || Array.isArray(inputs)) {
			return { message: 'Inputs must be a JSON object.' };
		}
		return { inputs: inputs as Record<string, unknown> };
	} catch {
		return { message: 'Inputs must be valid JSON.' };
	}
}

export const actions: Actions = {
	delete: deleteAction('workflows', '/workflows'),
	tag: itemTagAction('workflow'),
	revokeStanding: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/standing-approvals/{id}/revoke', {
			params: { path: { id } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not revoke it.') });
		}
		return { message: 'Revoked the standing approval.' };
	},
	save: async (event) => {
		const form = await event.request.formData();
		const yaml = formString(form, 'yaml');
		const parsed = fromYaml(yaml);
		if ('error' in parsed) return fail(400, { yaml, message: parsed.error });
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/workflows/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: {
				revision: Number(formString(form, 'revision')),
				document: parsed.document as Record<string, unknown>
			}
		});
		if (!data) {
			return fail(response.status, {
				yaml,
				message: problemMessage(problem, 'Could not save the draft.')
			});
		}
		return {
			saved: true,
			message:
				data.diagnostics.length === 0
					? 'Draft saved. It is ready to publish.'
					: `Draft saved, with ${data.diagnostics.length} problem${data.diagnostics.length === 1 ? '' : 's'} to fix before publishing.`
		};
	},
	// The name and description live in the draft's metadata: they're set
	// there and the draft saved (with any other unsaved edits sent along).
	details: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const description = formString(form, 'description').trim();
		if (!name) return fail(400, { message: 'Give the workflow a name.' });
		let document: unknown;
		const yaml = form.get('yaml');
		if (typeof yaml === 'string') {
			const parsed = fromYaml(yaml);
			if ('error' in parsed) {
				return fail(400, { message: `Fix the YAML first: ${parsed.error}` });
			}
			document = parsed.document;
		} else {
			try {
				document = JSON.parse(formString(form, 'document'));
			} catch {
				document = undefined;
			}
		}
		if (typeof document !== 'object' || document === null || Array.isArray(document)) {
			return fail(400, { message: 'The workflow could not be read.' });
		}
		const doc = document as Record<string, unknown>;
		const metadata =
			typeof doc.metadata === 'object' && doc.metadata !== null && !Array.isArray(doc.metadata)
				? (doc.metadata as Record<string, unknown>)
				: {};
		metadata.name = name;
		if (description) metadata.description = description;
		else delete metadata.description;
		doc.metadata = metadata;
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/workflows/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: { revision: Number(formString(form, 'revision')), document: doc }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the details.')
			});
		}
		return { saved: true, message: 'Details saved to the draft.' };
	},
	saveDocument: async (event) => {
		const form = await event.request.formData();
		let document: unknown;
		try {
			document = JSON.parse(formString(form, 'document'));
		} catch {
			return fail(400, { message: 'The workflow could not be read.' });
		}
		if (typeof document !== 'object' || document === null || Array.isArray(document)) {
			return fail(400, { message: 'The workflow could not be read.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/workflows/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: {
				revision: Number(formString(form, 'revision')),
				document: document as Record<string, unknown>
			}
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the draft.')
			});
		}
		return {
			saved: true,
			message:
				data.diagnostics.length === 0
					? 'Draft saved. It is ready to publish.'
					: `Draft saved, with ${data.diagnostics.length} problem${data.diagnostics.length === 1 ? '' : 's'} to fix before publishing.`
		};
	},
	publish: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/workflows/{id}/publish', {
			params: { path: { id: event.params.id } },
			body: { notes: formString(form, 'notes') || null }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not publish the workflow.')
			});
		}
		return { message: `Published version ${data.version}.` };
	},
	run: async (event) => {
		const form = await event.request.formData();
		const parsed = inputsFrom(form);
		if ('message' in parsed) return fail(400, { runMessage: parsed.message });
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/workflows/{id}/runs', {
			params: { path: { id: event.params.id } },
			body: { inputs: parsed.inputs, test: formString(form, 'test') === 'true' }
		});
		if (!data) {
			return fail(response.status, {
				runMessage: problemMessage(problem, 'Could not start the run.')
			});
		}
		redirect(303, `/runs/${data.id}`);
	},
	archive: async (event) => {
		const { response, error: problem } = await api(event).POST('/api/v1/workflows/{id}/archive', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not archive it.') });
		}
		return { message: 'Archived. It no longer runs or answers its webhooks.' };
	},
	runAs: async (event) => {
		const form = await event.request.formData();
		const account = formString(form, 'serviceAccountId');
		const { response, error: problem } = await api(event).PUT('/api/v1/workflows/{id}/run-as', {
			params: { path: { id: event.params.id } },
			body: { serviceAccountId: account || null }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not change it.') });
		}
		return { message: account ? 'Triggered runs now act as that account.' : 'Run-as cleared.' };
	},
	saveTemplate: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/workflows/{id}/template', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				category: formString(form, 'category'),
				description: formString(form, 'description')
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return {
			message: `Saved as the template “${data.name}”${data.hasForm ? ', with its form' : ''}.`
		};
	},
	restore: async (event) => {
		const { response, error: problem } = await api(event).POST('/api/v1/workflows/{id}/restore', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not restore it.') });
		}
		return { message: 'Restored.' };
	}
};

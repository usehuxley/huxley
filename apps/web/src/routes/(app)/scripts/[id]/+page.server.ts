import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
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
	// The Huxley agent's approvals of the version shown (none while agents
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
	const agentRun = canRun
		? {
				version: shown ?? 0,
				parameters: runVersion?.parameters ?? { type: 'object' },
				devices: devices
					.filter((d) => d.status === 'active' && (d.ceiling ?? '').startsWith('scripts'))
					.map((d) => ({ id: d.id, hostname: d.hostname, os: d.os, orgId: d.orgId })),
				runs
			}
		: null;
	return {
		script: script.data,
		agentApprovals,
		agentRun,
		versions: versions.data ?? [],
		old: old ?? null,
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null }))
	};
};

export const actions: Actions = {
	tag: itemTagAction('script'),
	runOnDevices: async (event) => {
		const form = await event.request.formData();
		const deviceIds = form.getAll('deviceId').map(String);
		let parameters: Record<string, unknown>;
		try {
			parameters = JSON.parse(formString(form, 'parameters') || '{}') as Record<string, unknown>;
		} catch {
			return fail(400, { message: 'The parameters must be valid JSON.' });
		}
		const timeout = Number.parseInt(formString(form, 'timeoutSecs'), 10);
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/agents/tasks', {
			body: {
				scriptId: event.params.id,
				version: Number.parseInt(formString(form, 'version'), 10),
				deviceIds,
				parameters,
				timeoutSecs: Number.isFinite(timeout) ? timeout : null
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not run it.') });
		}
		return {
			message: `Queued on ${data.length} ${data.length === 1 ? 'device' : 'devices'}. Devices pick it up when they next check in.`
		};
	},
	save: async (event) => {
		const form = await event.request.formData();
		const source = formString(form, 'source');
		const parametersText = formString(form, 'parameters');
		let parameters: Record<string, unknown>;
		try {
			parameters = JSON.parse(parametersText || '{}') as Record<string, unknown>;
		} catch {
			return fail(400, {
				source,
				parametersText,
				message: 'The parameters must be valid JSON.'
			});
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/scripts/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: { source, parameters, revision: Number(formString(form, 'revision')) }
		});
		if (!data) {
			return fail(response.status, {
				source,
				parametersText,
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

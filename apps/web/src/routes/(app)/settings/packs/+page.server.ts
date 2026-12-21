import { error, fail } from '@sveltejs/kit';
import type { components } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

type Review = components['schemas']['Review'];

/** The largest pack the API accepts. */
const MAX_PACK_BYTES = 20 * 1024 * 1024;

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const orgs = (await client.GET('/api/v1/orgs')).data ?? [];
	const orgId = event.url.searchParams.get('org') ?? orgs[0]?.id;
	if (!orgId) error(404, 'No organization to install packs in.');
	const { data, response } = await client.GET('/api/v1/packs', { params: { query: { orgId } } });
	if (response.status === 403 || response.status === 404) {
		error(403, 'You do not have access to packs here.');
	}
	if (!data) error(503, 'Could not load packs.');
	// What can be exported from here (lists you can't see come back empty).
	const [
		builtin,
		registries,
		integrations,
		workflows,
		forms,
		scripts,
		snippets,
		reports,
		reportBlocks,
		widgets,
		dashboards,
		kbTemplates,
		datasets,
		history,
		packConnections
	] = await Promise.all([
		client.GET('/api/v1/packs/builtin'),
		client.GET('/api/v1/packs/registry', { params: { query: { orgId } } }),
		client.GET('/api/v1/integrations'),
		client.GET('/api/v1/workflows'),
		client.GET('/api/v1/forms'),
		client.GET('/api/v1/scripts'),
		client.GET('/api/v1/snippets'),
		client.GET('/api/v1/reports'),
		client.GET('/api/v1/report-blocks'),
		client.GET('/api/v1/widgets'),
		client.GET('/api/v1/dashboards'),
		client.GET('/api/v1/kb/templates'),
		client.GET('/api/v1/datasets'),
		client.GET('/api/v1/packs/history', { params: { query: { orgId } } }),
		client.GET('/api/v1/packs/connections', { params: { query: { orgId } } })
	]);
	const here = <T extends { orgId: string; id: string; key: string; name: string }>(items?: T[]) =>
		(items ?? [])
			.filter((i) => i.orgId === orgId)
			.map((i) => ({ id: i.id, key: i.key, name: i.name }));
	return {
		installed: data,
		builtin: builtin.data ?? [],
		registries: registries.data ?? [],
		// Versions installed before, to roll back to.
		history: history.data ?? [],
		// The connections installed packs need, and which each uses.
		packConnections: packConnections.data ?? [],
		orgId,
		orgs: orgs.map((o) => ({ id: o.id, name: o.name })),
		exportable: {
			integrations: here(integrations.data),
			workflows: here(workflows.data),
			forms: here(forms.data),
			scripts: here(scripts.data),
			snippets: here(snippets.data),
			reports: here(reports.data),
			reportBlocks: here(reportBlocks.data),
			widgets: here(widgets.data),
			// Shared dashboards only: personal ones and built-in ones (and
			// organizations' own versions of those) stay out of packs.
			dashboards: here(
				(dashboards.data ?? [])
					.filter((d) => !d.builtinKey && !d.ownerUserId && d.orgId && d.key)
					.map((d) => ({ id: d.id, key: d.key!, name: d.name, orgId: d.orgId! }))
			),
			kbTemplates: here(kbTemplates.data),
			datasets: here(datasets.data)
		}
	};
};

export const actions: Actions = {
	upload: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const file = form.get('pack');
		if (!(file instanceof File) || file.size === 0) {
			return fail(400, { message: 'Choose a .hxpack file.' });
		}
		if (file.size > MAX_PACK_BYTES) {
			return fail(413, { message: 'Packs are at most 20 MB.' });
		}
		// A raw body: the typed client only sends JSON.
		const response = await event.fetch(
			`${apiUrl}/api/v1/packs/uploads?orgId=${encodeURIComponent(orgId)}`,
			{
				method: 'POST',
				headers: { ...apiHeaders(event), 'content-type': 'application/octet-stream' },
				body: await file.arrayBuffer()
			}
		);
		const body: unknown = await response.json().catch(() => null);
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(body as never, 'That pack could not be read.')
			});
		}
		return { review: body as Review, orgId };
	},
	rollback: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/packs/history/{id}/review', {
			params: { path: { id: formString(form, 'historyId') }, query: { orgId } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not review it.') });
		}
		return { review: data, orgId };
	},
	reviewBuiltin: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const [owner = '', name = ''] = formString(form, 'key').split('/');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/packs/builtin/{owner}/{name}', {
			params: { path: { owner, name }, query: { orgId } }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not review it.') });
		}
		return { review: data, orgId };
	},
	reviewRegistry: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/packs/registry/review', {
			params: { query: { orgId } },
			body: {
				registry: Number(formString(form, 'registry')),
				key: formString(form, 'key'),
				version: formString(form, 'version')
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not review it.') });
		}
		return { review: data, orgId };
	},
	install: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'uploadId');
		const orgId = formString(form, 'orgId');
		const version = formString(form, 'version');
		// Integrations whose installed overlay the upgrade replaces.
		const replaceOverlays = form.getAll('replaceOverlays').map(String);
		const replaceDrafts = form.getAll('replaceDrafts').map(String);
		const replaceSettings = form.getAll('replaceSettings').map(String);
		const archiveRemoved = form.getAll('archiveRemoved').map(String);
		// The connection chosen for each one the pack needs, by alias.
		const connections: Record<string, string> = {};
		for (const [name, value] of form.entries()) {
			if (name.startsWith('connection.') && typeof value === 'string' && value) {
				connections[name.slice('connection.'.length)] = value;
			}
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/packs/uploads/{id}/install', {
			params: { path: { id } },
			body: {
				orgId,
				version,
				replaceOverlays,
				replaceDrafts,
				replaceSettings,
				archiveRemoved,
				connections
			}
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not install it.') });
		}
		return {
			message: `Installed ${data.key} ${data.version}. Its workflows are published with their triggers off: switch them on when you're ready.`
		};
	},
	/** Chooses the connection an installed pack uses for one it needs. */
	bindConnection: async (event) => {
		const form = await event.request.formData();
		const connectionId = formString(form, 'connectionId');
		const { response, error: problem } = await api(event).PUT('/api/v1/packs/connections', {
			body: {
				orgId: formString(form, 'orgId'),
				packKey: formString(form, 'packKey'),
				alias: formString(form, 'alias'),
				connectionId: connectionId || null
			}
		});
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not change the connection.')
			});
		}
		return { message: 'Connection saved.' };
	}
};

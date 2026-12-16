import { error, fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { deleteAction } from '#lib/server/archive.ts';
import { loadFolders } from '#lib/server/folders.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';

/** Reports or report blocks (ADR-133): their API paths and names. */
export type ReportKind = 'reports' | 'report-blocks';

const ONE: Record<ReportKind, string> = { reports: 'Report', 'report-blocks': 'Report block' };
const ENTITY = { reports: 'report', 'report-blocks': 'report_block' } as const;

// Every kind has the same paths; the typed client knows them by the
// reports' names.
const p = (kind: ReportKind, rest = '') => `/api/v1/${kind}/{id}${rest}` as '/api/v1/reports/{id}';

/** What a report's or report block's editor needs. */
export async function loadReportItem(event: RequestEvent, kind: ReportKind) {
	const client = api(event);
	const id = event.params.id ?? '';
	const params = { path: { id } };
	const [item, versions, tagging, folders, blocks] = await Promise.all([
		client.GET(p(kind), { params }),
		client.GET(p(kind, '/versions') as '/api/v1/reports/{id}/versions', { params }),
		loadItemTags(event, ENTITY[kind], id),
		loadFolders(event, ENTITY[kind]),
		client.GET('/api/v1/report-blocks')
	]);
	if (item.response.status === 404) error(404, `${ONE[kind]} not found.`);
	if (!item.data) error(503, `Could not load the ${ONE[kind].toLowerCase()}.`);
	const wanted = Number(event.url.searchParams.get('version'));
	const old =
		wanted && wanted !== item.data.currentVersion
			? (
					await client.GET(
						p(kind, '/versions/{version}') as '/api/v1/reports/{id}/versions/{version}',
						{ params: { path: { id, version: wanted } } }
					)
				).data
			: undefined;
	let defaults = null;
	if (kind === 'reports' && item.data.record) {
		const d = await client.GET('/api/v1/reports/defaults', {
			params: { query: { orgId: item.data.orgId } }
		});
		defaults = d.data?.find((r) => r.record === item.data?.record) ?? null;
	}
	return {
		item: item.data,
		versions: versions.data ?? [],
		old: old ?? null,
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null })),
		blockKeys: (blocks.data ?? [])
			.filter((b) => b.currentVersion && !b.archived && b.id !== id)
			.map((b) => ({ value: b.key, label: `${b.name} (${b.key})` })),
		defaults
	};
}

/** The editor's form actions. */
export function reportItemActions(kind: ReportKind, listPath: string) {
	const id = (event: RequestEvent) => ({ path: { id: event.params.id ?? '' } });
	return {
		delete: deleteAction(kind, listPath),
		tag: itemTagAction(ENTITY[kind]),
		save: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const raw = formString(form, 'spec');
			let spec: Record<string, unknown>;
			try {
				spec = JSON.parse(raw) as Record<string, unknown>;
			} catch {
				return fail(400, { spec: raw, message: 'The report could not be read.' });
			}
			const {
				data,
				error: problem,
				response
			} = await api(event).PUT(p(kind, '/draft') as '/api/v1/reports/{id}/draft', {
				params: id(event),
				body: { spec: spec as never, revision: Number(formString(form, 'revision')) }
			});
			if (!data) {
				return fail(response.status, {
					spec: raw,
					message: problemMessage(problem, 'Could not save the draft.')
				});
			}
			return { message: 'Draft saved.' };
		},
		publish: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const {
				data,
				error: problem,
				response
			} = await api(event).POST(p(kind, '/publish') as '/api/v1/reports/{id}/publish', {
				params: id(event),
				body: { notes: formString(form, 'notes') || null }
			});
			if (!data) {
				return fail(response.status, { message: problemMessage(problem, 'Could not publish it.') });
			}
			return { message: `Published version ${data.currentVersion}.` };
		},
		details: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const { error: problem, response } = await api(event).PATCH(p(kind), {
				params: id(event),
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
		archive: async (event: RequestEvent) => {
			await api(event).POST(p(kind, '/archive') as '/api/v1/reports/{id}/archive', {
				params: id(event)
			});
			return { message: 'Archived.' };
		},
		restore: async (event: RequestEvent) => {
			await api(event).POST(p(kind, '/restore') as '/api/v1/reports/{id}/restore', {
				params: id(event)
			});
			return { message: 'Restored.' };
		}
	};
}

/** Choosing a report for its record kind's PDFs, or going back to the built-in one. */
export const reportDefaultActions = {
	useForRecords: async (event: RequestEvent) => {
		const form = await event.request.formData();
		const record = formString(form, 'record');
		const { error: problem, response } = await api(event).PUT('/api/v1/reports/defaults/{record}', {
			params: { path: { record } },
			body: { orgId: formString(form, 'orgId'), reportId: event.params.id ?? '' }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not choose it.') });
		}
		return { message: 'Record PDFs use this report now.' };
	},
	useBuiltin: async (event: RequestEvent) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/reports/defaults/{record}',
			{
				params: {
					path: { record: formString(form, 'record') },
					query: { orgId: formString(form, 'orgId') }
				}
			}
		);
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not change it.') });
		}
		return { message: 'Record PDFs use the built-in report again.' };
	}
};

import { error, fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { deleteAction } from '#lib/server/archive.ts';
import { loadFolders } from '#lib/server/folders.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';

/**
 * Reports or report blocks (ADR-133), or widgets (ADR-134, stored the same
 * way): their API paths and names.
 */
export type ReportKind = 'reports' | 'report-blocks' | 'widgets';

const ONE: Record<ReportKind, string> = {
	reports: 'Report',
	'report-blocks': 'Report block',
	widgets: 'Widget'
};
const ENTITY = { reports: 'report', 'report-blocks': 'report_block', widgets: 'widget' } as const;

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
	// A data report can be emailed on a schedule (with workflow:write).
	const canSchedule = kind === 'reports' && !item.data.record;
	const audiences = canSchedule ? (await client.GET('/api/v1/dashboard-audiences')).data : null;
	let defaults = null;
	if (kind === 'reports' && item.data.record) {
		const d = await client.GET('/api/v1/reports/defaults', {
			params: { query: { orgId: item.data.orgId } }
		});
		defaults = d.data?.find((r) => r.record === item.data?.record) ?? null;
	}
	// A record report previews with a made-up record (its fields listed in
	// the designer), or a recent real one.
	let samples: Record<string, unknown> = {};
	let records: { value: string; label: string }[] = [];
	if (kind === 'reports') {
		const builtins = await client.GET('/api/v1/reports/builtins');
		samples = Object.fromEntries(
			(builtins.data ?? []).filter((b) => b.sample).map((b) => [b.record, b.sample])
		);
		records = await recentRecords(client, item.data.record ?? null);
	}
	return {
		item: item.data,
		samples,
		records,
		versions: versions.data ?? [],
		old: old ?? null,
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null })),
		blockKeys: (blocks.data ?? [])
			.filter((b) => b.currentVersion && !b.archived && b.id !== id)
			.map((b) => ({ value: b.key, label: `${b.name} (${b.key})` })),
		defaults,
		canSchedule,
		teams: audiences?.teams ?? []
	};
}

/**
 * Emails a published data report on a schedule: made as a workflow at the
 * report's organization, with a schedule trigger and a `core.report.send`
 * step, published at once.
 */
export async function scheduleReport(event: RequestEvent) {
	const form = await event.request.formData();
	const { data: report } = await api(event).GET('/api/v1/reports/{id}', {
		params: { path: { id: event.params.id ?? '' } }
	});
	if (!report) return fail(404, { schedule: 'Could not find the report.' });
	const hour = Math.min(23, Math.max(0, Number(formString(form, 'hour')) || 8));
	const cron = {
		daily: `0 ${hour} * * *`,
		weekly: `0 ${hour} * * 1`,
		monthly: `0 ${hour} 1 * *`
	}[formString(form, 'cadence') as 'daily' | 'weekly' | 'monthly'];
	if (!cron) return fail(422, { schedule: 'Pick how often.' });
	const {
		data: workflow,
		error: problem,
		response
	} = await api(event).POST('/api/v1/workflows', {
		body: {
			orgId: report.orgId,
			document: {
				apiVersion: 'usehuxley.io/v1',
				kind: 'Workflow',
				metadata: {
					key: `report-${report.key}-${Date.now().toString(36)}`.slice(0, 64),
					name: `Email “${report.name}”`,
					description: `Emails the ${report.name} report (PDF) on a schedule.`
				},
				spec: {
					triggers: [{ type: 'schedule', cron }],
					steps: [
						{
							id: 'send',
							type: 'core.report.send',
							with: { report: report.key, to: formString(form, 'to') }
						}
					]
				}
			}
		}
	});
	if (!workflow) {
		return fail(response.status, { schedule: problemMessage(problem, 'Could not schedule it.') });
	}
	const published = await api(event).POST('/api/v1/workflows/{id}/publish', {
		params: { path: { id: workflow.id } },
		body: {}
	});
	if (published.response.status !== 200) {
		return fail(published.response.status, {
			schedule: 'Scheduled as a draft: publish it to start.'
		});
	}
	return { scheduled: workflow.id };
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

/**
 * Up to 25 recent records of a kind to preview a record report with
 * (sc-253, sc-254, sc-285), each as you'd find it: number or reference,
 * then what it is and whose. None you can't see, and none for a kind
 * whose module is off (the list is refused).
 */
async function recentRecords(
	client: ReturnType<typeof api>,
	record: string | null
): Promise<{ value: string; label: string }[]> {
	const take = <T>(list: T[] | undefined, label: (t: T) => string, id: (t: T) => string) =>
		(list ?? []).slice(0, 25).map((t) => ({ value: id(t), label: label(t) }));
	const quiet = <T>(p: Promise<{ data?: T }>) => p.then((r) => r.data).catch(() => undefined);
	switch (record) {
		case 'invoice':
			return take(
				await quiet(client.GET('/api/v1/invoices')),
				(i) => `INV-${i.number} · ${i.orgName}${i.issuedOn ? ` · ${i.issuedOn}` : ''}`,
				(i) => i.id
			);
		case 'quote':
			return take(
				await quiet(client.GET('/api/v1/quotes')),
				(q) => `Q-${q.number} · ${q.title} · ${q.orgName}`,
				(q) => q.id
			);
		case 'purchase_order':
			return take(
				await quiet(client.GET('/api/v1/purchase-orders')),
				(o) => `PO-${o.number} · ${o.vendorName}`,
				(o) => o.id
			);
		case 'ticket': {
			const page = await quiet(
				client.GET('/api/v1/tickets', { params: { query: { state: 'all', limit: 25 } } })
			);
			return take(
				page?.items,
				(t) => `${t.reference} · ${t.title} · ${t.orgName}`,
				(t) => t.id
			);
		}
		case 'agreement':
			return take(
				await quiet(client.GET('/api/v1/agreements')),
				(a) => `${a.name} · ${a.orgName}`,
				(a) => a.id
			);
		case 'policy':
			return take(
				await quiet(client.GET('/api/v1/grc/policies')),
				(p) => `${p.title} · ${p.orgName}`,
				(p) => p.id
			);
		case 'business_review':
			return take(
				await quiet(client.GET('/api/v1/advisory/business-reviews')),
				(r) => `${r.title} · ${r.orgName}`,
				(r) => r.id
			);
		default:
			return [];
	}
}

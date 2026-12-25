import { fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/** A record kind whose PDF template settings show (sc-253, sc-254, sc-302). */
export type PdfRecord =
	'invoice' | 'quote' | 'purchase_order' | 'ticket' | 'agreement' | 'policy' | 'business_review';

/**
 * Each record kind's card: its title, the noun for its records, where its
 * PDFs go (shown on invoices and quotes), and the module it belongs to (a
 * client's page shows the kinds whose module is on).
 */
export const PDF_RECORDS: Record<
	PdfRecord,
	{ label: string; noun: string; plural: string; goesTo?: string; module: string }
> = {
	invoice: {
		label: 'Invoice',
		noun: 'invoice',
		plural: 'invoices',
		goesTo: 'downloads, the portal and emailed invoices',
		module: 'billing'
	},
	quote: {
		label: 'Quote',
		noun: 'quote',
		plural: 'quotes',
		goesTo: 'downloads, the portal and emailed quotes',
		module: 'sales'
	},
	purchase_order: {
		label: 'Purchase Order',
		noun: 'purchase order',
		plural: 'purchase orders',
		module: 'inventory'
	},
	ticket: { label: 'Ticket', noun: 'ticket', plural: 'tickets', module: 'servicedesk' },
	agreement: { label: 'Agreement', noun: 'agreement', plural: 'agreements', module: 'contracts' },
	policy: { label: 'Policy', noun: 'policy', plural: 'policies', module: 'grc' },
	business_review: {
		label: 'Business Review',
		noun: 'business review',
		plural: 'business reviews',
		module: 'advisory'
	}
};

interface Org {
	id: string;
	name: string;
	kind: string;
	parentId?: string | null;
}

/**
 * The template (report, ADR-133) a record kind's PDFs use at each provider
 * organization (or, with `only`, at that one organization: a client's page,
 * sc-285): chosen there, inherited from above, or the built-in one; and the
 * published reports for the kind each could use instead (its own and those
 * above it). Nothing when the person can't see reports; each organization
 * says whether they may change it there (`report:manage` at it).
 */
export async function loadRecordPdf(
	event: RequestEvent,
	record: PdfRecord,
	orgs: Org[],
	granted: string[],
	only?: string
) {
	return (await loadRecordPdfs(event, [record], orgs, granted, only))?.[0] ?? null;
}

/** {@link loadRecordPdf} for several record kinds, asking the API once for all of them. */
export async function loadRecordPdfs(
	event: RequestEvent,
	records: PdfRecord[],
	orgs: Org[],
	granted: string[],
	only?: string
) {
	if (!granted.includes('report:read')) return null;
	const client = api(event);
	const providers = only
		? orgs.filter((o) => o.id === only)
		: orgs.filter((o) => o.kind === 'provider');
	const [reports, ...defaults] = await Promise.all([
		client.GET('/api/v1/reports'),
		...providers.map((o) =>
			client.GET('/api/v1/reports/defaults', { params: { query: { orgId: o.id } } })
		)
	]);
	const byId = new Map(orgs.map((o) => [o.id, o]));
	const above = (id: string) => {
		const ids = new Set<string>();
		for (let o = byId.get(id); o; o = o.parentId ? byId.get(o.parentId) : undefined) ids.add(o.id);
		return ids;
	};
	return records.map((record) => {
		const published = (reports.data ?? []).filter(
			(r) => r.record === record && r.currentVersion && !r.archived
		);
		return {
			record,
			...PDF_RECORDS[record],
			canManage: granted.includes('report:manage'),
			client: !!only,
			orgs: providers.map((o, i) => {
				const d = defaults[i]?.data?.find((r) => r.record === record);
				const mine = above(o.id);
				return {
					orgId: o.id,
					name: o.name,
					canManage: d?.canManage ?? false,
					chosen: d?.chosen ?? null,
					here: d?.here ?? false,
					from: d?.chosen && !d.here ? (byId.get(d.chosen.orgId)?.name ?? null) : null,
					options: published
						.filter((r) => mine.has(r.orgId))
						.map((r) => ({ value: r.id, label: `${r.name} (${r.key})` }))
				};
			})
		};
	});
}

export type RecordPdf = NonNullable<Awaited<ReturnType<typeof loadRecordPdf>>>;

/** Customize (copy what's in use and open it), choose another, or go back to the built-in. */
export const recordPdfActions = {
	customizePdf: async (event: RequestEvent) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/reports/defaults/{record}/customize', {
			params: { path: { record: formString(form, 'record') } },
			body: { orgId: formString(form, 'orgId') }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not customize it.') });
		}
		redirect(303, `/reports/${data.id}`);
	},
	choosePdf: async (event: RequestEvent) => {
		const form = await event.request.formData();
		const reportId = formString(form, 'reportId');
		if (!reportId) return fail(400, { message: 'Pick a template.' });
		const { error: problem, response } = await api(event).PUT('/api/v1/reports/defaults/{record}', {
			params: { path: { record: formString(form, 'record') } },
			body: { orgId: formString(form, 'orgId'), reportId }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not choose it.') });
		}
		return { message: 'Template chosen.' };
	},
	resetPdf: async (event: RequestEvent) => {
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
			return fail(response.status, { message: problemMessage(problem, 'Could not reset it.') });
		}
		return { message: 'Back to the built-in template.' };
	}
};

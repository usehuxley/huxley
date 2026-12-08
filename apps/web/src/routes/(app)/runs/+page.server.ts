import { error } from '@sveltejs/kit';
import { parseRange } from '#lib/runs/format.ts';
import { api } from '#lib/server/api.ts';
import type { PageServerLoad } from './$types';

const STATUSES = ['queued', 'running', 'succeeded', 'failed', 'cancelled'] as const;
type Status = (typeof STATUSES)[number];
/** Runs per page of the All runs list. */
const PAGE = 50;

/**
 * Two views: every run (filtered by status, paged), or failed runs grouped
 * by cause over a period. Either way one run is shown beside the list: the
 * one picked, or the first.
 */
export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = event.url.searchParams;
	const view = params.get('view') === 'failures' ? 'failures' : 'all';
	const range = parseRange(params.get('range'));
	const raw = params.get('status') ?? '';
	const status = (STATUSES as readonly string[]).includes(raw) ? (raw as Status) : undefined;
	const before = params.get('before') ?? undefined;
	const q = params.get('q')?.trim() ?? '';

	const [failures, runs, workflows] = await Promise.all([
		client.GET('/api/v1/runs/failures', { params: { query: { range } } }),
		view === 'all'
			? client.GET('/api/v1/runs', {
					params: { query: { status, before, q: q || undefined, limit: PAGE } }
				})
			: null,
		view === 'all' ? client.GET('/api/v1/workflows') : null
	]);
	if (!failures.data || (runs && !runs.data)) error(503, 'Could not load runs.');
	const workflowNames: Record<string, string> = Object.fromEntries(
		(workflows?.data ?? []).map((w) => [w.id, w.name])
	);

	// The failures view searches its groups by workflow name.
	const needle = q.toLowerCase();
	const groups = needle
		? failures.data.groups.filter((g) => g.workflowName.toLowerCase().includes(needle))
		: failures.data.groups;
	const group =
		view === 'failures' ? (groups.find((g) => g.key === params.get('group')) ?? groups[0]) : null;
	const picked = params.get('run');
	const runId =
		view === 'failures'
			? (group?.runs.find((r) => r.id === picked)?.id ?? group?.runs[0]?.id)
			: (picked ?? runs?.data?.[0]?.id);

	let selected = null;
	if (runId) {
		const [run, insight] = await Promise.all([
			client.GET('/api/v1/runs/{id}', { params: { path: { id: runId } } }),
			client.GET('/api/v1/runs/{id}/insight', { params: { path: { id: runId } } })
		]);
		if (run.data && insight.data) {
			const name =
				(run.data.workflowId && workflowNames[run.data.workflowId]) ||
				group?.workflowName ||
				'Workflow';
			selected = { run: run.data, insight: insight.data, workflowName: name };
		}
	}

	return {
		view,
		range,
		status: status ?? '',
		failures: { ...failures.data, groups },
		group: group ?? null,
		q,
		before: before ?? '',
		pageSize: PAGE,
		runs: runs?.data ?? [],
		workflowNames,
		selected
	};
};

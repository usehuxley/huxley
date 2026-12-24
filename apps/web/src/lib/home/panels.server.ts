import type { RequestEvent } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { panelShows, type Viewer } from './panels.ts';

/**
 * What the panels on a page need (sc-263), loaded only for the panels it
 * places that the viewer can use: your work, your approvals, the runs you
 * started, and your links.
 */
export async function loadPanels(
	event: RequestEvent,
	user: Viewer & { id: string },
	cells: { panel?: string | null }[]
) {
	const used = new Set(
		cells.map((c) => c.panel).filter((p): p is string => !!p && panelShows(p, user))
	);
	const client = api(event);
	const [work, approvals, runs, links] = await Promise.all([
		used.has('work-summary') || used.has('needs-you')
			? client
					.GET('/api/v1/my-work')
					.then((r) => r.data ?? null)
					.catch(() => null)
			: null,
		used.has('approvals') || used.has('work-summary')
			? client
					.GET('/api/v1/approvals')
					.then((r) => (r.data ?? []).filter((a) => a.status === 'pending'))
					.catch(() => [])
			: [],
		used.has('my-runs')
			? client
					.GET('/api/v1/runs', { params: { query: { limit: 30 } } })
					.then((r) => (r.data ?? []).filter((run) => run.actorId === user.id).slice(0, 5))
					.catch(() => [])
			: [],
		used.has('links')
			? client
					.GET('/api/v1/links')
					.then((r) => r.data ?? [])
					.catch(() => [])
			: []
	]);
	// The workflows' names, for the runs.
	const names = new Map<string, string>();
	if (runs.length > 0) {
		const workflows = await client
			.GET('/api/v1/workflows')
			.then((r) => r.data ?? [])
			.catch(() => []);
		for (const w of workflows) names.set(w.id, w.name);
	}
	return {
		work,
		approvals,
		links,
		runs: runs.map((run) => ({
			...run,
			workflowName: (run.workflowId && names.get(run.workflowId)) || 'Test run'
		}))
	};
}

export type PanelData = Awaited<ReturnType<typeof loadPanels>>;

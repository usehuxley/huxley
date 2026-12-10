/**
 * A run drawn on its workflow: which steps ran and how they ended, and
 * which edges the run went along, for the read-only canvas of the Runs page.
 */
import { HANDLERS, type Layout } from '#lib/workflows/editor/layout.ts';

export type StepState = 'succeeded' | 'failed' | 'running' | 'waiting' | 'cancelled' | 'skipped';
export type EdgeState = 'taken' | 'failed' | 'none';

/** Worst first: a loop step whose iterations ended differently shows the worst. */
const ORDER: StepState[] = ['failed', 'running', 'waiting', 'cancelled', 'succeeded', 'skipped'];

/** How each step (by id) ended, across its attempts and loop iterations. */
export function stepStates(steps: { stepId: string; status: string }[]): Map<string, StepState> {
	const out = new Map<string, StepState>();
	for (const s of steps) {
		const state = s.status as StepState;
		if (!ORDER.includes(state)) continue;
		const had = out.get(s.stepId);
		if (!had || ORDER.indexOf(state) < ORDER.indexOf(had)) out.set(s.stepId, state);
	}
	return out;
}

/**
 * Which edges the run went along: from a node it got past to one it
 * reached. Markers (joins, ends, the finish) count as reached when an edge
 * into them was taken. `failed` marks the edge into a step that failed.
 */
export function edgeStates(
	placed: Layout,
	states: Map<string, StepState>,
	runStatus: string
): Map<string, EdgeState> {
	const stepOf = new Map<string, string>();
	for (const n of placed.nodes) if (n.kind === 'step') stepOf.set(n.id, String(n.step.id));
	const reachedMarkers = new Set<string>(['start']);
	if (runStatus === 'succeeded') reachedMarkers.add('end');

	const reached = (node: string): boolean => {
		const step = stepOf.get(node);
		if (step === undefined) return reachedMarkers.has(node);
		const s = states.get(step);
		return s !== undefined && s !== 'skipped';
	};
	// Got past it: a step that succeeded (a loop or branch that finished),
	// or a marker the run reached.
	const passed = (node: string): boolean => {
		const step = stepOf.get(node);
		if (step === undefined) return reachedMarkers.has(node);
		return states.get(step) === 'succeeded';
	};

	// A completion handler's steps start from its own marker, when they ran.
	const handlers = new Set<string>(HANDLERS.map((h) => h.key));
	for (const e of placed.edges) {
		if (handlers.has(e.source) && reached(e.target)) reachedMarkers.add(e.source);
	}
	// Markers are reached through edges, which may come in any order:
	// repeat until nothing changes.
	for (let changed = true; changed;) {
		changed = false;
		for (const e of placed.edges) {
			if (e.loop || stepOf.has(e.target) || reachedMarkers.has(e.target)) continue;
			if (passed(e.source)) {
				reachedMarkers.add(e.target);
				changed = true;
			}
		}
	}

	const out = new Map<string, EdgeState>();
	for (const e of placed.edges) {
		const target = stepOf.get(e.target);
		if (target !== undefined && states.get(target) === 'failed' && passed(e.source)) {
			out.set(e.id, 'failed');
		} else if (!e.loop && passed(e.source) && reached(e.target)) {
			out.set(e.id, 'taken');
		} else {
			out.set(e.id, 'none');
		}
	}
	return out;
}

/** Steps that hold others, and fail when one inside them does. */
const CONTAINERS = ['if', 'switch', 'foreach', 'parallel', 'try'];

/**
 * The step a run failed at: one that failed and isn't a container of the
 * one that did, the last of those to start (as the server picks it).
 */
export function failedStepId(
	steps: { stepId: string; stepType: string; status: string; startedAt: string }[]
): string | null {
	const failed = steps
		.filter((s) => s.status === 'failed')
		.sort(
			(a, b) =>
				Number(!CONTAINERS.includes(a.stepType)) - Number(!CONTAINERS.includes(b.stepType)) ||
				a.startedAt.localeCompare(b.startedAt)
		);
	return failed.at(-1)?.stepId ?? null;
}

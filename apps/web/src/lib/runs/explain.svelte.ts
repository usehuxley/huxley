/**
 * AI explanations of failed runs, asked for on demand and kept per run
 * while the page is open, so going back to a run doesn't ask (and spend)
 * again.
 */
import { resolve } from '$app/paths';
import type { components } from '@usehuxley/api-client';

export type Explanation = components['schemas']['RunExplanation'];

export interface Asked {
	busy: boolean;
	failure: string | null;
	answer: Explanation | null;
	/** Shown (it can be closed and opened again without asking again). */
	open: boolean;
}

class Explanations {
	byRun = $state<Record<string, Asked>>({});

	of(runId: string): Asked | undefined {
		return this.byRun[runId];
	}

	/** Shows the run's explanation, asking for it unless it's already here. */
	async show(runId: string) {
		const had = this.byRun[runId];
		if (had?.answer || had?.busy) {
			had.open = true;
			return;
		}
		this.byRun[runId] = { busy: true, failure: null, answer: null, open: true };
		const entry = this.byRun[runId];
		try {
			const res = await fetch(resolve('/(app)/runs/[id]/explain', { id: runId }), {
				method: 'POST'
			});
			const body = (await res.json()) as Explanation | { message: string };
			if (res.ok && 'summary' in body) entry.answer = body;
			else entry.failure = 'message' in body ? body.message : 'Could not explain it.';
		} catch {
			entry.failure = 'Could not reach Huxley. Try again.';
		} finally {
			entry.busy = false;
		}
	}

	close(runId: string) {
		const had = this.byRun[runId];
		if (had) had.open = false;
	}

	/** Forgets a failed attempt and asks again. */
	retry(runId: string) {
		delete this.byRun[runId];
		return this.show(runId);
	}
}

export const explanations = new Explanations();

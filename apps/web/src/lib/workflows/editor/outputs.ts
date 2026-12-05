import { isStep, type Path } from './catalog.ts';

/** Where a workflow's outputs are, as a selection: the Finish node. */
export const OUTPUTS_PATH: Path = ['spec', 'outputs'];

/** The workflow's outputs (`spec.outputs`), by name. */
export function outputsOf(document: unknown): Record<string, unknown> {
	const spec = isStep(document) && isStep(document.spec) ? document.spec : {};
	return isStep(spec.outputs) ? spec.outputs : {};
}

/** A line for the Finish node: what the workflow returns. */
export function outputsSummary(document: unknown): string {
	const names = Object.keys(outputsOf(document));
	return names.length ? `Returns ${names.join(', ')}` : 'No outputs';
}

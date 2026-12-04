/** Where the triggers are, as a selection's path key. */
export const TRIGGERS_KEY = 'spec.triggers';

/** Blocks that hold steps directly (a `[n]` after one of these is a step). */
const BLOCKS = new Set(['steps', 'then', 'else', 'default', 'catch', 'finally', 'on_error']);

/**
 * The step a diagnostic belongs to: its path up to the last step index.
 * `spec.steps[2].cases[0].steps[1].output` → `spec.steps[2].cases[0].steps[1]`;
 * `spec.steps[0].id` → `spec.steps[0]`; `spec.triggers[1].cron` →
 * `spec.triggers`; `metadata.key` → undefined.
 */
export function ownerOf(path: string): string | undefined {
	// The triggers' problems show on the start node and its panel.
	if (path === 'spec.triggers' || path.startsWith('spec.triggers[')) return TRIGGERS_KEY;
	const pattern = /(?:^|\.)([a-z_]+)\[(\d+)\]/g;
	let owner: string | undefined;
	for (let match = pattern.exec(path); match; match = pattern.exec(path)) {
		if (BLOCKS.has(match[1])) owner = path.slice(0, match.index + match[0].length);
	}
	return owner;
}

/** A path key back to its path: `spec.steps[2].then[0]` →
 * `['spec', 'steps', 2, 'then', 0]`. */
export function keyPath(key: string): (string | number)[] {
	const path: (string | number)[] = [];
	for (const match of key.matchAll(/([A-Za-z_]+)|\[(\d+)\]/g)) {
		path.push(match[2] === undefined ? match[1] : Number(match[2]));
	}
	return path;
}

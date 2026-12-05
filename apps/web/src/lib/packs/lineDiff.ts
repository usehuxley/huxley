/** One line of a diff: kept, added (only in the new text) or removed. */
export type DiffLine = { kind: 'same' | 'add' | 'del'; text: string };

/** Unchanged lines between changes, collapsed: how many were skipped. */
export type DiffRow = DiffLine | { kind: 'skip'; count: number };

/** Lines past which the diff isn't worked out (each text is shown whole). */
const MAX_CELLS = 4_000_000;

/**
 * The lines of `before` and `after`, in order, marked kept, removed or
 * added (a longest-common-subsequence diff). Very long texts come back as
 * all of `before` removed and all of `after` added.
 */
export function lineDiff(before: string, after: string): DiffLine[] {
	const a = before === '' ? [] : before.replace(/\n$/, '').split('\n');
	const b = after === '' ? [] : after.replace(/\n$/, '').split('\n');
	if (a.length * b.length > MAX_CELLS) {
		return [
			...a.map((text) => ({ kind: 'del' as const, text })),
			...b.map((text) => ({ kind: 'add' as const, text }))
		];
	}
	// lcs[i][j]: the longest common run of a[i..] and b[j..].
	const lcs: Uint32Array[] = Array.from(
		{ length: a.length + 1 },
		() => new Uint32Array(b.length + 1)
	);
	for (let i = a.length - 1; i >= 0; i--) {
		for (let j = b.length - 1; j >= 0; j--) {
			lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
		}
	}
	const out: DiffLine[] = [];
	let i = 0;
	let j = 0;
	while (i < a.length && j < b.length) {
		if (a[i] === b[j]) {
			out.push({ kind: 'same', text: a[i] });
			i++;
			j++;
		} else if (lcs[i + 1][j] >= lcs[i][j + 1]) {
			out.push({ kind: 'del', text: a[i++] });
		} else {
			out.push({ kind: 'add', text: b[j++] });
		}
	}
	while (i < a.length) out.push({ kind: 'del', text: a[i++] });
	while (j < b.length) out.push({ kind: 'add', text: b[j++] });
	return out;
}

/** The diff with long runs of kept lines collapsed, keeping `context` around changes. */
export function collapsed(lines: DiffLine[], context = 3): DiffRow[] {
	const near = lines.map(() => false);
	lines.forEach((line, i) => {
		if (line.kind === 'same') return;
		for (let k = Math.max(0, i - context); k <= Math.min(lines.length - 1, i + context); k++) {
			near[k] = true;
		}
	});
	const rows: DiffRow[] = [];
	let skipped = 0;
	lines.forEach((line, i) => {
		if (near[i]) {
			if (skipped) rows.push({ kind: 'skip', count: skipped });
			skipped = 0;
			rows.push(line);
		} else {
			skipped++;
		}
	});
	if (skipped) rows.push({ kind: 'skip', count: skipped });
	return rows;
}

import { describe, expect, it } from 'vitest';
import { collapsed, lineDiff } from './lineDiff.ts';

describe('lineDiff', () => {
	it('marks kept, removed and added lines in order', () => {
		expect(lineDiff('a\nb\nc\n', 'a\nB\nc\nd\n')).toEqual([
			{ kind: 'same', text: 'a' },
			{ kind: 'del', text: 'b' },
			{ kind: 'add', text: 'B' },
			{ kind: 'same', text: 'c' },
			{ kind: 'add', text: 'd' }
		]);
	});

	it('handles a file only on one side', () => {
		expect(lineDiff('', 'x\ny')).toEqual([
			{ kind: 'add', text: 'x' },
			{ kind: 'add', text: 'y' }
		]);
		expect(lineDiff('x', '')).toEqual([{ kind: 'del', text: 'x' }]);
	});

	it('collapses long runs of kept lines around changes', () => {
		const before = Array.from({ length: 20 }, (_, i) => `line ${i}`).join('\n');
		const after = before.replace('line 10', 'changed');
		const rows = collapsed(lineDiff(before, after), 2);
		expect(rows[0]).toEqual({ kind: 'skip', count: 8 });
		expect(rows.filter((r) => r.kind === 'add')).toEqual([{ kind: 'add', text: 'changed' }]);
		expect(rows.at(-1)).toEqual({ kind: 'skip', count: 7 });
	});
});

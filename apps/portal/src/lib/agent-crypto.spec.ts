import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

// The portal's copy of the agent crypto module must stay the same as the
// staff app's, which the Rust interop tests check against.
const body = (path: string) => {
	const text = readFileSync(new URL(path, import.meta.url), 'utf8');
	return text.slice(text.indexOf('*/') + 2);
};

describe('agent-crypto', () => {
	it('is the same code as the staff app’s', () => {
		expect(body('./agent-crypto.ts')).toBe(body('../../../web/src/lib/agent-crypto.ts'));
	});
});

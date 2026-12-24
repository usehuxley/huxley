import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { RuleTester } from 'eslint';
import svelteParser from 'svelte-eslint-parser';
import { afterAll, describe, it } from 'vitest';
import rule from '../src/keep-query-on-actions.js';

RuleTester.describe = describe;
RuleTester.it = it;
RuleTester.itOnly = it.only;

// Route folders: one whose load reads its query, one whose doesn't.
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'keep-query-'));
const reads = path.join(root, 'reads');
const plain = path.join(root, 'plain');
fs.mkdirSync(reads);
fs.mkdirSync(plain);
fs.writeFileSync(
	path.join(reads, '+page.server.ts'),
	"export const load = ({ url }) => ({ org: url.searchParams.get('org') });"
);
fs.writeFileSync(path.join(plain, '+page.server.ts'), 'export const load = () => ({});');
afterAll(() => fs.rmSync(root, { recursive: true, force: true }));

const page = (dir) => path.join(dir, '+page.svelte');
const kitImport = `<script>import { enhance } from '$app/forms';</script>`;
const ours = `<script>import { enhance } from '#lib/enhance.ts';</script>`;

const tester = new RuleTester({ languageOptions: { parser: svelteParser } });

tester.run('keep-query-on-actions', rule, {
	valid: [
		// Our enhance, or a plain form that keeps its query.
		{
			code: `${ours}<form method="POST" action="?/save" use:enhance></form>`,
			filename: page(reads)
		},
		{ code: `<form method="POST" action={act('save')}></form>`, filename: page(reads) },
		// Pages that don't read their query, and components.
		{ code: `${kitImport}<form method="POST" action="?/save"></form>`, filename: page(plain) },
		{ code: kitImport, filename: path.join(reads, 'Card.svelte') },
		// Other imports from $app/forms.
		{ code: `<script>import { applyAction } from '$app/forms';</script>`, filename: page(reads) },
		// A page that reads its query in its own script.
		{
			code: `<script>import { page } from '$app/state';</script><form method="GET"></form>`,
			filename: page(plain)
		}
	],
	invalid: [
		{ code: kitImport, filename: page(reads), errors: [{ messageId: 'kitEnhance' }] },
		{
			code: `<form method="POST" action="?/save"></form>`,
			filename: page(reads),
			errors: [{ messageId: 'bareAction', data: { action: '?/save', name: 'save' } }]
		},
		{
			code: `<script>import { enhance } from '$app/forms'; const q = page.url.searchParams;</script>`,
			filename: page(plain),
			errors: [{ messageId: 'kitEnhance' }]
		}
	]
});

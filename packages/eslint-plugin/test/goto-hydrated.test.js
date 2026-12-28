import { RuleTester } from 'eslint';
import { describe, it } from 'vitest';
import rule from '../src/goto-hydrated.js';

RuleTester.describe = describe;
RuleTester.it = it;
RuleTester.itOnly = it.only;

const tester = new RuleTester({
	languageOptions: { ecmaVersion: 'latest', sourceType: 'module' }
});

tester.run('goto-hydrated', rule, {
	valid: [
		"await gotoHydrated(page, '/tickets');",
		'await reloadHydrated(page);',
		'await goBackHydrated(page);',
		'await goForwardHydrated(page);',
		// Other calls named alike are fine.
		"await page.waitForURL('/tickets');",
		"router['goto']('/x');"
	],
	invalid: [
		{
			code: "await page.goto('/tickets');",
			errors: [{ messageId: 'goto', data: { page: 'page' } }]
		},
		{
			code: 'const r = await visitor.goto(url);',
			errors: [{ messageId: 'goto', data: { page: 'visitor' } }]
		},
		{
			code: 'await owner.reload();',
			errors: [{ messageId: 'reload', data: { page: 'owner' } }]
		},
		{
			code: 'await page.goBack();',
			errors: [{ messageId: 'goBack', data: { page: 'page' } }]
		},
		{
			code: "await tech.goForward({ waitUntil: 'load' });",
			errors: [{ messageId: 'goForward', data: { page: 'tech' } }]
		}
	]
});

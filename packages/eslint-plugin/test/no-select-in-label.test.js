import { RuleTester } from 'eslint';
import svelteParser from 'svelte-eslint-parser';
import { describe, it } from 'vitest';
import rule from '../src/no-select-in-label.js';

RuleTester.describe = describe;
RuleTester.it = it;
RuleTester.itOnly = it.only;

const tester = new RuleTester({ languageOptions: { parser: svelteParser } });
const wrapped = (name) => [{ messageId: 'wrapped', data: { name } }];

tester.run('no-select-in-label', rule, {
	valid: [
		// Tied with for/id: the name is just the label.
		'<label for="s">Status</label><select id="s"><option>Open</option></select>',
		'<div><label for="s">Status</label><Select id="s" options={[]} /></div>',
		// Named on its own.
		'<label>Status <select aria-label="Status"><option>Open</option></select></label>',
		'<label>Status <Select aria-labelledby="h" options={[]} /></label>',
		'<label>Status <CurrencySelect {...rest} aria-label="Currency" /></label>',
		// Other controls are fine wrapped.
		'<label>Name <input /></label>',
		'<label>Tags <SearchSelect /></label>',
		// A snippet's content renders where it's used, not in the label.
		'<label>Pick {#snippet s()}<select></select>{/snippet}</label>'
	],
	invalid: [
		{
			code: '<label>Status <select><option>Open</option></select></label>',
			errors: wrapped('select')
		},
		{
			code: '<label class="flex">Status <div><Select options={[]} /></div></label>',
			errors: wrapped('Select')
		},
		{
			code: '<label>Currency <CurrencySelect bind:value /></label>',
			errors: wrapped('CurrencySelect')
		},
		{
			// A spread might carry a name, but nothing can tell: say it outright.
			code: '<label>Status {#if x}<Select {...props} />{/if}</label>',
			errors: wrapped('Select')
		},
		{
			// {ariaLabel} sets an attribute called ariaLabel, not aria-label.
			code: '<script>let ariaLabel = "x";</script><label><select {ariaLabel}></select></label>',
			errors: wrapped('select')
		},
		{
			code: '<label>Tags <SearchSelect /></label>',
			options: [{ names: ['SearchSelect'] }],
			errors: wrapped('SearchSelect')
		}
	]
});

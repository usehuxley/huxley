import gotoHydrated from './goto-hydrated.js';
import keepQueryOnActions from './keep-query-on-actions.js';
import noSelectInLabel from './no-select-in-label.js';

/** Huxley's own lint rules for the Svelte apps. */
const plugin = {
	meta: { name: '@usehuxley/eslint-plugin' },
	rules: {
		'goto-hydrated': gotoHydrated,
		'keep-query-on-actions': keepQueryOnActions,
		'no-select-in-label': noSelectInLabel
	},
	configs: {}
};

/** Turns on every rule: the component rules for .svelte files, the test
 * rule for end-to-end specs. */
plugin.configs.recommended = [
	{
		files: ['**/*.svelte'],
		plugins: { huxley: plugin },
		rules: {
			'huxley/keep-query-on-actions': 'error',
			'huxley/no-select-in-label': 'error'
		}
	},
	{
		files: ['**/*.e2e.ts', '**/*.e2e.js'],
		plugins: { huxley: plugin },
		rules: { 'huxley/goto-hydrated': 'error' }
	}
];

export default plugin;

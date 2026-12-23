import noSelectInLabel from './no-select-in-label.js';

/** Huxley's own lint rules for the Svelte apps. */
const plugin = {
	meta: { name: '@usehuxley/eslint-plugin' },
	rules: { 'no-select-in-label': noSelectInLabel },
	configs: {}
};

/** Turns on every rule for .svelte files. */
plugin.configs.recommended = {
	files: ['**/*.svelte'],
	plugins: { huxley: plugin },
	rules: { 'huxley/no-select-in-label': 'error' }
};

export default plugin;

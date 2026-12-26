/**
 * In end-to-end specs, `page.goto(url)` and `page.reload()` return before the
 * app has hydrated. A field filled then is reset by hydration (a number typed
 * into a field that had one is appended: 3 + "6" → 36), and a click can do
 * nothing (sc-323, sc-334). Use `gotoHydrated(page, url)` and
 * `reloadHydrated(page)` from `@usehuxley/e2e`, which wait for
 * `html[data-hydrated]`.
 *
 * A page the API serves (`/hooks/…`) never hydrates: keep `page.goto` there
 * and disable this rule for the line, saying why.
 */

const NAVIGATIONS = new Set(['goto', 'reload']);

/** @type {import('eslint').Rule.RuleModule} */
export default {
	meta: {
		type: 'problem',
		docs: {
			description:
				'Navigate with gotoHydrated/reloadHydrated in end-to-end specs, so fills and clicks wait for hydration'
		},
		schema: [],
		messages: {
			goto: 'Use gotoHydrated({{page}}, …) from @usehuxley/e2e: it waits until the page is hydrated. For a page the API serves, disable this rule for the line and say why.',
			reload:
				'Use reloadHydrated({{page}}) from @usehuxley/e2e: it waits until the page is hydrated again.'
		}
	},
	create(context) {
		return {
			CallExpression(node) {
				const callee = node.callee;
				if (
					callee.type !== 'MemberExpression' ||
					callee.computed ||
					callee.property.type !== 'Identifier' ||
					!NAVIGATIONS.has(callee.property.name)
				)
					return;
				context.report({
					node,
					messageId: callee.property.name,
					data: { page: context.sourceCode.getText(callee.object) }
				});
			}
		};
	}
};

/**
 * In end-to-end specs, `page.goto(url)`, `page.reload()`, `page.goBack()` and
 * `page.goForward()` return before the app has hydrated. A field filled then is reset by hydration (a number typed
 * into a field that had one is appended: 3 + "6" → 36), and a click can do
 * nothing (sc-323, sc-334, sc-358). Use `gotoHydrated(page, url)`,
 * `reloadHydrated(page)`, `goBackHydrated(page)` and `goForwardHydrated(page)`
 * from `@usehuxley/e2e`, which wait for `html[data-hydrated]`.
 *
 * A full-page redirect (a form post, `location.href = …`) followed by a fill
 * is not flagged: nothing in the source says the click navigates. After one,
 * `await hydrated(page)` before filling.
 *
 * A page the API serves (`/hooks/…`) never hydrates: keep `page.goto` there
 * and disable this rule for the line, saying why.
 */

const NAVIGATIONS = new Set(['goto', 'reload', 'goBack', 'goForward']);

/** @type {import('eslint').Rule.RuleModule} */
export default {
	meta: {
		type: 'problem',
		docs: {
			description:
				'Navigate with gotoHydrated/reloadHydrated/goBackHydrated/goForwardHydrated in end-to-end specs, so fills and clicks wait for hydration'
		},
		schema: [],
		messages: {
			goto: 'Use gotoHydrated({{page}}, …) from @usehuxley/e2e: it waits until the page is hydrated. For a page the API serves, disable this rule for the line and say why.',
			reload:
				'Use reloadHydrated({{page}}) from @usehuxley/e2e: it waits until the page is hydrated again.',
			goBack:
				'Use goBackHydrated({{page}}) from @usehuxley/e2e: it waits until the page is hydrated again.',
			goForward:
				'Use goForwardHydrated({{page}}) from @usehuxley/e2e: it waits until the page is hydrated again.'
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

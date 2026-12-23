/**
 * A select wrapped in a <label> takes its accessible name from the whole
 * label, every <option> included ("Status Open Pending Closed"): noisy for
 * screen readers, and it breaks Playwright's getByLabel. Tie the label to the
 * select with for/id instead, or name the select with aria-label or
 * aria-labelledby (sc-231, sc-233).
 */

/** Native selects and the shared components that render one. */
const DEFAULT_NAMES = ['select', 'Select', 'CurrencySelect'];
const NAMING = new Set(['aria-label', 'aria-labelledby']);

/** The element's tag or component name, e.g. "select", "Select" or "ui.Select". */
function elementName(name) {
	if (name.type === 'SvelteName' || name.type === 'Identifier') return name.name;
	if (name.type === 'SvelteMemberExpressionName')
		return `${elementName(name.object)}.${name.property.name}`;
	return '';
}

/** Whether the element names itself with aria-label or aria-labelledby. */
function namesItself(node) {
	return node.startTag.attributes.some(
		(a) =>
			(a.type === 'SvelteAttribute' || a.type === 'SvelteShorthandAttribute') &&
			NAMING.has(a.key.name)
	);
}

/** The <label> element the node sits in, if any (a snippet's content renders elsewhere). */
function wrappingLabel(node) {
	for (let p = node.parent; p; p = p.parent) {
		if (p.type === 'SvelteSnippetBlock') return null;
		if (p.type === 'SvelteElement' && p.kind === 'html' && elementName(p.name) === 'label')
			return p;
	}
	return null;
}

/** @type {import('eslint').Rule.RuleModule} */
export default {
	meta: {
		type: 'problem',
		docs: {
			description: 'Disallow a select inside a <label> unless it has aria-label or aria-labelledby'
		},
		schema: [
			{
				type: 'object',
				properties: {
					names: { type: 'array', items: { type: 'string' }, uniqueItems: true }
				},
				additionalProperties: false
			}
		],
		messages: {
			wrapped:
				'<{{name}}> inside a <label> takes every option into its accessible name. Tie the label to it with for/id, or give it aria-label or aria-labelledby.'
		}
	},
	create(context) {
		const names = new Set(context.options[0]?.names ?? DEFAULT_NAMES);
		return {
			SvelteElement(node) {
				const name = elementName(node.name);
				if (!names.has(name)) return;
				if (node.kind === 'html' && name !== 'select') return;
				if (namesItself(node) || !wrappingLabel(node)) return;
				context.report({ node: node.startTag, messageId: 'wrapped', data: { name } });
			}
		};
	}
};

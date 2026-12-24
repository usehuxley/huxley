/**
 * A form posting to a bare `?/action` leaves the page's query out of the
 * address it posts to, and SvelteKit's `enhance` then goes to that address:
 * after any save, a page that keeps `?org=`, `?tab=`, filters or paging in
 * its address jumps back to the default (sc-219, sc-284, sc-302).
 *
 * On a route page (`+page.svelte`) that reads its query, in its own script
 * or in its `+page.ts`/`+page.server.ts` load, this reports:
 * - `enhance` imported from `$app/forms`: use `#lib/enhance.ts`, which
 *   stays on the page as it is;
 * - a `<form>` with a bare `action="?/name"` and no `use:enhance`: a plain
 *   post lands on the address without the query. Keep it with
 *   `action={act('name')}` (`#lib/enhance.ts`).
 */
import fs from 'node:fs';
import path from 'node:path';

/** What in a load or page script means it reads the address's query. */
const DEFAULT_READS = ['searchParams', 'homeOrg(', 'loadCompany(', 'loadCompanies('];

/** Whether the file (if it's there) mentions any of `reads`. */
function mentions(file, reads) {
	try {
		const text = fs.readFileSync(file, 'utf8');
		return reads.some((r) => text.includes(r));
	} catch {
		return false;
	}
}

/** The attribute `name` of a start tag, if it's there. */
function attribute(tag, name) {
	return tag.attributes.find((a) => a.type === 'SvelteAttribute' && a.key.name === name);
}

/** Whether the start tag has `use:enhance`. */
function enhanced(tag) {
	return tag.attributes.some(
		(a) => a.type === 'SvelteDirective' && a.kind === 'Action' && a.key.name.name === 'enhance'
	);
}

/** An attribute's value when it's plain text, e.g. "?/save". */
function literal(attr) {
	if (!attr || attr.value.length !== 1) return null;
	const [v] = attr.value;
	return v.type === 'SvelteLiteral' ? v.value : null;
}

/** @type {import('eslint').Rule.RuleModule} */
export default {
	meta: {
		type: 'problem',
		docs: {
			description: 'On pages that read their query, keep it on form actions (use #lib/enhance.ts)'
		},
		schema: [
			{
				type: 'object',
				properties: {
					reads: { type: 'array', items: { type: 'string' }, uniqueItems: true }
				},
				additionalProperties: false
			}
		],
		messages: {
			kitEnhance:
				'This page reads its query (?org=, ?tab=, filters…). SvelteKit’s enhance goes to the address the form posted to, which drops it: import enhance from #lib/enhance.ts instead.',
			bareAction:
				'This page reads its query (?org=, ?tab=, filters…), and a plain post to "{{action}}" lands without it: use action={act(\'{{name}}\')} from #lib/enhance.ts, or use:enhance.'
		}
	},
	create(context) {
		const file = context.filename;
		if (path.basename(file) !== '+page.svelte') return {};
		const reads = context.options[0]?.reads ?? DEFAULT_READS;
		const dir = path.dirname(file);
		const own = context.sourceCode.text;
		const readsQuery =
			reads.some((r) => own.includes(r)) ||
			['+page.ts', '+page.server.ts', '+page.js', '+page.server.js'].some((f) =>
				mentions(path.join(dir, f), reads)
			);
		if (!readsQuery) return {};
		return {
			ImportDeclaration(node) {
				if (node.source.value !== '$app/forms') return;
				for (const s of node.specifiers) {
					if (s.type === 'ImportSpecifier' && s.imported.name === 'enhance') {
						context.report({ node: s, messageId: 'kitEnhance' });
					}
				}
			},
			SvelteElement(node) {
				if (node.kind !== 'html' || node.name.name !== 'form') return;
				const tag = node.startTag;
				if (enhanced(tag)) return;
				const action = literal(attribute(tag, 'action'));
				if (!action?.startsWith('?/')) return;
				context.report({
					node: tag,
					messageId: 'bareAction',
					data: { action, name: action.slice(2) }
				});
			}
		};
	}
};

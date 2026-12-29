/**
 * Expression autocomplete for GraphQL request steps (sc-375): what a
 * step's query selects, read from the query itself, with the types of the
 * fields from the API's introspected schema when it has been read. A
 * step's output is `{ data, errors, … }`, so its selection becomes
 * `steps.<id>.output.data.<field>.<field>…`.
 *
 * Schemas are kept per organization and connection (`graphqlSchemaKey`):
 * what one sees can differ from what another sees, so one organization's
 * schema never completes another's workflow.
 */

import type { Suggestion } from './suggest.ts';

/** A field the query selects: its key in the response (the alias, or
 * the field's name), the schema field, and what it selects in turn. */
export interface Selected {
	key: string;
	field: string;
	children: Selected[];
}

/** An operation's root selection. */
export interface Selection {
	operation: 'query' | 'mutation' | 'subscription';
	fields: Selected[];
}

/** What autocomplete needs of a schema: the root types, and each object
 * (or interface) type's fields as GraphQL type notation, e.g. `[Issue!]!`. */
export interface GraphqlTypes {
	queryType?: string | null;
	mutationType?: string | null;
	subscriptionType?: string | null;
	types: Record<string, Record<string, string>>;
}

/** Where a schema is kept: by organization, API and connection. */
export function graphqlSchemaKey(
	orgId: string | undefined,
	api: string,
	connection: string | undefined
): string {
	return `${orgId ?? ''}/${api}/${connection ?? ''}`;
}

type Token = { kind: 'name' | 'punct'; value: string };

/** The query's names and punctuation; strings, numbers, commas and
 * comments are left out (only the shape matters here). */
function tokenize(text: string): Token[] {
	const tokens: Token[] = [];
	let i = 0;
	while (i < text.length) {
		const c = text[i];
		if (c === '#') {
			while (i < text.length && text[i] !== '\n') i++;
		} else if (/[\s,]/.test(c)) {
			i++;
		} else if (text.startsWith('"""', i)) {
			const end = text.indexOf('"""', i + 3);
			i = end < 0 ? text.length : end + 3;
		} else if (c === '"') {
			i++;
			while (i < text.length && text[i] !== '"' && text[i] !== '\n') {
				i += text[i] === '\\' ? 2 : 1;
			}
			i++;
		} else if (text.startsWith('...', i)) {
			tokens.push({ kind: 'punct', value: '...' });
			i += 3;
		} else if (/[A-Za-z_]/.test(c)) {
			const start = i;
			while (i < text.length && /\w/.test(text[i])) i++;
			tokens.push({ kind: 'name', value: text.slice(start, i) });
		} else if (/[-\d]/.test(c)) {
			while (i < text.length && /[-+\w.]/.test(text[i])) i++;
		} else {
			tokens.push({ kind: 'punct', value: c });
			i++;
		}
	}
	return tokens;
}

/** Most fragment spreads followed inside each other. */
const MAX_DEPTH = 12;

function merge(into: Selected[], more: Selected[]) {
	for (const s of more) {
		const same = into.find((f) => f.key === s.key);
		if (same) merge(same.children, s.children);
		else into.push({ ...s, children: [...s.children] });
	}
}

/** The first operation in `query` (or the one named `operationName`)
 * and what it selects, with fragments spread in; `null` if it can't be
 * read. */
export function parseSelection(query: string, operationName?: string): Selection | null {
	const tokens = tokenize(query);
	let pos = 0;
	const peek = (o = 0) => tokens[pos + o];
	const is = (value: string, o = 0) => peek(o)?.value === value;
	/** Skips a balanced `(…)` or `[…]`. */
	function skipGroup(open: string, close: string) {
		if (!is(open)) return;
		let depth = 0;
		do {
			if (is(open)) depth++;
			else if (is(close)) depth--;
			pos++;
		} while (pos < tokens.length && depth > 0);
	}
	function skipDirectives() {
		while (is('@') && peek(1)?.kind === 'name') {
			pos += 2;
			skipGroup('(', ')');
		}
	}

	type Raw =
		| { kind: 'field'; key: string; field: string; children: Raw[] }
		| { kind: 'spread'; name: string }
		| { kind: 'inline'; children: Raw[] };
	function selectionSet(): Raw[] {
		const out: Raw[] = [];
		if (!is('{')) return out;
		pos++;
		while (pos < tokens.length && !is('}')) {
			if (is('...')) {
				pos++;
				if (is('on') && peek(1)?.kind === 'name') {
					pos += 2;
					skipDirectives();
					out.push({ kind: 'inline', children: selectionSet() });
				} else if (is('{') || is('@')) {
					skipDirectives();
					out.push({ kind: 'inline', children: selectionSet() });
				} else if (peek()?.kind === 'name') {
					out.push({ kind: 'spread', name: peek().value });
					pos++;
					skipDirectives();
				}
				continue;
			}
			const first = peek();
			if (first?.kind !== 'name') {
				pos++;
				continue;
			}
			pos++;
			const key = first.value;
			let field = first.value;
			if (is(':') && peek(1)?.kind === 'name') {
				field = peek(1).value;
				pos += 2;
			}
			skipGroup('(', ')');
			skipDirectives();
			out.push({ kind: 'field', key, field, children: selectionSet() });
		}
		pos++; // the `}`
		return out;
	}

	const fragments = new Map<string, Raw[]>();
	const operations: { name?: string; operation: Selection['operation']; raw: Raw[] }[] = [];
	while (pos < tokens.length) {
		if (is('{')) {
			operations.push({ operation: 'query', raw: selectionSet() });
		} else if (is('fragment') && peek(1)?.kind === 'name') {
			const name = peek(1).value;
			pos += 2;
			if (is('on')) pos += 2;
			skipDirectives();
			fragments.set(name, selectionSet());
		} else if (is('query') || is('mutation') || is('subscription')) {
			const operation = peek().value as Selection['operation'];
			pos++;
			let name: string | undefined;
			if (peek()?.kind === 'name') {
				name = peek().value;
				pos++;
			}
			skipGroup('(', ')');
			skipDirectives();
			operations.push({ name, operation, raw: selectionSet() });
		} else {
			pos++;
		}
	}
	const chosen =
		(operationName && operations.find((o) => o.name === operationName)) || operations[0];
	if (!chosen) return null;

	function resolveAll(raw: Raw[], depth: number): Selected[] {
		const out: Selected[] = [];
		for (const r of raw) {
			if (r.kind === 'field') {
				merge(out, [{ key: r.key, field: r.field, children: resolveAll(r.children, depth) }]);
			} else if (r.kind === 'inline') {
				merge(out, resolveAll(r.children, depth));
			} else if (depth < MAX_DEPTH) {
				merge(out, resolveAll(fragments.get(r.name) ?? [], depth + 1));
			}
		}
		return out;
	}
	return { operation: chosen.operation, fields: resolveAll(chosen.raw, 0) };
}

/** The named type in a type's notation: `[Issue!]!` → `Issue`. */
function namedType(notation: string): string {
	return notation.replace(/[[\]!]/g, '');
}

/** Whether a type's notation is a list. */
function isList(notation: string): boolean {
	return notation.startsWith('[');
}

/** Most names offered for one step. */
const MAX_NAMES = 200;
/** Deepest field offered. */
const MAX_LEVELS = 8;

/**
 * The output names a GraphQL request step's query gives, under
 * `steps.<id>.output.data`. With the schema, each field's type is shown
 * and the names go as deep as the query does, stopping at lists (whose
 * items are read with a loop or a filter). Without it, only the
 * top-level fields are offered. A paged step's output is its items.
 */
export function graphqlOutputNames(
	id: string,
	step: Record<string, unknown>,
	schema?: GraphqlTypes
): Suggestion[] {
	const out = `steps.${id}.output`;
	if (step.paginate && typeof step.paginate === 'object') {
		return [
			{ label: `${out}.items`, detail: 'Every page’s items' },
			{ label: `${out}.pages`, detail: 'Pages read' },
			{ label: `${out}.truncated`, detail: 'Stopped at max_pages' }
		];
	}
	const request = step.with as Record<string, unknown> | undefined;
	// A subscription (sc-375) collects events: each one's data.
	const subscribed = !!request?.subscription && typeof request.subscription === 'object';
	const data = subscribed ? `${out}.events[0]` : `${out}.data`;
	const names: Suggestion[] = subscribed
		? [
				{ label: `${out}.events`, detail: 'Each event’s data' },
				{ label: `${out}.count`, detail: 'Events collected' },
				{ label: `${out}.ended`, detail: 'events, time or complete' },
				{ label: `${out}.errors`, detail: 'Events’ errors (with allow_errors)' }
			]
		: [
				{ label: `${out}.data`, detail: 'The response’s data' },
				{ label: `${out}.errors`, detail: 'Its errors (with allow_errors)' }
			];
	const query = typeof request?.query === 'string' ? request.query : '';
	const operationName =
		typeof request?.operation_name === 'string' ? request.operation_name : undefined;
	const selection = query ? parseSelection(query, operationName) : null;
	if (!selection) return names;
	const root =
		selection.operation === 'mutation'
			? schema?.mutationType
			: selection.operation === 'subscription'
				? schema?.subscriptionType
				: schema?.queryType;
	const visit = (fields: Selected[], type: string | undefined, path: string, level: number) => {
		for (const f of fields) {
			if (names.length >= MAX_NAMES) return;
			const label = `${path}.${f.key}`;
			const notation =
				f.field === '__typename' ? 'String!' : type ? schema?.types[type]?.[f.field] : undefined;
			names.push({ label, detail: notation ?? 'Selected field' });
			if (!schema || !notation || isList(notation) || level >= MAX_LEVELS) continue;
			visit(f.children, namedType(notation), label, level + 1);
		}
	};
	visit(selection.fields, root ?? undefined, data, 1);
	return names;
}

/** The output names for a visible step, if it's a GraphQL request: with
 * the schema kept for its organization, API and connection, if any. */
export function graphqlOutputsFor(
	orgId: string | undefined,
	schemas: Record<string, GraphqlTypes> | undefined
) {
	return (id: string, step: Record<string, unknown>): Suggestion[] => {
		if (step.type !== 'graphql.request') return [];
		const connection = typeof step.connection === 'string' ? step.connection : undefined;
		const schema =
			typeof step.api === 'string' && step.api
				? schemas?.[graphqlSchemaKey(orgId, step.api, connection)]
				: undefined;
		return graphqlOutputNames(id, step, schema);
	};
}

/** Another step kind's output names, and a GraphQL request's. */
export function andGraphqlOutputs(
	other: (id: string, step: Record<string, unknown>) => Suggestion[],
	orgId: string | undefined,
	schemas: Record<string, GraphqlTypes> | undefined
) {
	const graphql = graphqlOutputsFor(orgId, schemas);
	return (id: string, step: Record<string, unknown>): Suggestion[] => [
		...other(id, step),
		...graphql(id, step)
	];
}

/** The `[api, connection]` of every GraphQL request step with an API. */
export function graphqlStepsIn(document: unknown): [string, string | undefined][] {
	const found = new Map<string, [string, string | undefined]>();
	const visit = (value: unknown) => {
		if (Array.isArray(value)) value.forEach(visit);
		else if (value && typeof value === 'object') {
			const step = value as Record<string, unknown>;
			if (step.type === 'graphql.request' && typeof step.api === 'string' && step.api) {
				const connection = typeof step.connection === 'string' ? step.connection : undefined;
				found.set(`${step.api}/${connection ?? ''}`, [step.api, connection]);
			}
			Object.values(step).forEach(visit);
		}
	};
	visit(document);
	return [...found.values()];
}

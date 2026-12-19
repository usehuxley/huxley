/**
 * Turns a form's JSON Schema (and UI hints) into the fields to render:
 * the subset `huxley-forms` accepts.
 */

export type FieldKind =
	| 'text'
	| 'textarea'
	| 'secret'
	| 'email'
	| 'date'
	| 'datetime'
	| 'number'
	| 'integer'
	| 'boolean'
	| 'select'
	| 'multiselect'
	| 'time'
	| 'phone'
	| 'url'
	| 'switch'
	| 'slider'
	// Not questions: text and lines between them (`display` hints).
	| 'header'
	| 'divider'
	| 'callout';

/** Kinds that show something rather than ask: they have no answer. */
export const DISPLAY_KINDS = ['header', 'divider', 'callout'] as const;
export type DisplayKind = (typeof DISPLAY_KINDS)[number];
export const isDisplay = (kind: FieldKind): kind is DisplayKind =>
	(DISPLAY_KINDS as readonly string[]).includes(kind);

/** A callout's look. */
export type Tone = 'info' | 'success' | 'warning' | 'danger';
export const TONES: Tone[] = ['info', 'success', 'warning', 'danger'];

/** The pattern a phone number field checks by default. */
export const PHONE_PATTERN = '^\\+?[0-9 ().-]{6,24}$';

/** When a field is shown (a `show_if` hint). */
export interface ShowIf {
	field: string;
	equals?: unknown;
	in?: unknown[];
}

export interface Choice {
	value: string;
	label: string;
}

export interface Field {
	name: string;
	label: string;
	kind: FieldKind;
	required: boolean;
	help?: string;
	placeholder?: string;
	/** Fixed choices (`enum`). */
	options: string[];
	showIf?: ShowIf;
	/** Its choices are looked up through an integration (`options_from`). */
	lookup: boolean;
	/** The other fields whose answers the lookup's inputs read. */
	lookupReads?: string[];
	/** The looked-up choices are cached for a while (`options_from.cache`). */
	lookupCached?: boolean;
	/** A string field's `pattern`. */
	pattern?: string;
	/** A slider's range and step. */
	min?: number;
	max?: number;
	step?: number;
	/** A callout's look. */
	tone?: Tone;
}

type Obj = Record<string, unknown>;

/**
 * The fields whose answers the strings in `value` read, as
 * `{{ answers.<field> }}` (a lookup's inputs), in order, each once.
 */
export function answersRead(value: unknown): string[] {
	const out = new Set<string>();
	const walk = (v: unknown) => {
		if (typeof v === 'string') {
			for (const block of v.match(/\{\{[\s\S]*?\}\}|\{%[\s\S]*?%\}/g) ?? []) {
				for (const m of block.matchAll(/\banswers\.([A-Za-z_][A-Za-z0-9_]*)/g)) out.add(m[1]);
			}
		} else if (Array.isArray(v)) v.forEach(walk);
		else if (v && typeof v === 'object') Object.values(v).forEach(walk);
	};
	walk(value);
	return [...out];
}
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);
const text = (v: unknown) => (typeof v === 'string' ? v : undefined);
const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);

/** A UI hint that is a header, divider or callout rather than a field's hints. */
function displayOf(hint: unknown): DisplayKind | undefined {
	if (!isObj(hint) || typeof hint.display !== 'string') return undefined;
	return (DISPLAY_KINDS as readonly string[]).includes(hint.display)
		? (hint.display as DisplayKind)
		: undefined;
}

function kindOf(schema: Obj, hint: Obj): FieldKind {
	if (isObj(hint.options_from)) return schema.type === 'array' ? 'multiselect' : 'select';
	switch (schema.type) {
		case 'boolean':
			return hint.widget === 'switch' ? 'switch' : 'boolean';
		case 'integer':
			return hint.widget === 'slider' ? 'slider' : 'integer';
		case 'number':
			return hint.widget === 'slider' ? 'slider' : 'number';
		case 'array':
			return 'multiselect';
		default:
			if (Array.isArray(schema.enum)) return 'select';
			// Password-style: kept out of submissions, encrypted in runs.
			if (schema.writeOnly === true) return 'secret';
			if (schema.format === 'email') return 'email';
			if (schema.format === 'date') return 'date';
			if (schema.format === 'date-time') return 'datetime';
			if (schema.format === 'time') return 'time';
			if (schema.format === 'uri') return 'url';
			if (hint.widget === 'phone') return 'phone';
			return hint.widget === 'textarea' ? 'textarea' : 'text';
	}
}

function showIfOf(v: unknown): ShowIf | undefined {
	if (!isObj(v) || typeof v.field !== 'string') return undefined;
	return {
		field: v.field,
		...('equals' in v ? { equals: v.equals } : {}),
		...(Array.isArray(v.in) ? { in: v.in as unknown[] } : {})
	};
}

function matches(rule: ShowIf, answer: unknown): boolean {
	const wanted = 'equals' in rule ? [rule.equals] : rule.in;
	if (wanted === undefined) return answer !== undefined && answer !== null && answer !== '';
	const given = Array.isArray(answer) ? answer : [answer];
	return given.some((g) => wanted.some((w) => w === g));
}

/**
 * The fields shown for these answers: a field whose `show_if` doesn't
 * match is hidden, and so is one whose rule depends on a hidden field
 * (as the server decides).
 */
export function shownFields(fields: Field[], values: Record<string, unknown>): Set<string> {
	const hidden = new Set<string>();
	for (let changed = true; changed;) {
		changed = false;
		for (const f of fields) {
			if (hidden.has(f.name) || !f.showIf) continue;
			if (hidden.has(f.showIf.field) || !matches(f.showIf, values[f.showIf.field])) {
				hidden.add(f.name);
				changed = true;
			}
		}
	}
	return new Set(fields.map((f) => f.name).filter((n) => !hidden.has(n)));
}

/**
 * The form's fields, in `ui.order` (then schema) order. Headers, dividers
 * and callouts (UI hints with `display`) come in where `order` puts them,
 * or at the end; they have no answer.
 */
export function fieldsOf(schema: unknown, ui: unknown): Field[] {
	if (!isObj(schema) || !isObj(schema.properties)) return [];
	const props = schema.properties;
	const required = Array.isArray(schema.required) ? schema.required : [];
	const hints = isObj(ui) ? ui : {};
	const shows = (n: string) => !(n in props) && n !== 'order' && displayOf(hints[n]) !== undefined;
	const order = Array.isArray(hints.order)
		? hints.order.filter((n): n is string => typeof n === 'string' && (n in props || shows(n)))
		: [];
	// Each field once, even if `order` repeats a name.
	const names = [
		...new Set([...order, ...Object.keys(props), ...Object.keys(hints).filter(shows)])
	];
	return names.map((name) => {
		const hint = isObj(hints[name]) ? hints[name] : {};
		const display = name in props ? undefined : displayOf(hint);
		if (display) {
			const tone = TONES.find((t) => t === hint.tone);
			return {
				name,
				label: text(hint.title) ?? '',
				kind: display,
				required: false,
				help: text(hint.text),
				options: [],
				showIf: showIfOf(hint.show_if),
				lookup: false,
				...(display === 'callout' ? { tone: tone ?? 'info' } : {})
			};
		}
		const field = isObj(props[name]) ? props[name] : {};
		const items = isObj(field.items) ? field.items : {};
		const choices = field.type === 'array' ? items.enum : field.enum;
		const kind = kindOf(field, hint);
		return {
			name,
			label: text(field.title) ?? name,
			kind,
			required: required.includes(name),
			help: text(hint.help) ?? text(field.description),
			placeholder: text(hint.placeholder),
			options: Array.isArray(choices) ? choices.map(String) : [],
			showIf: showIfOf(hint.show_if),
			lookup: isObj(hint.options_from),
			...(isObj(hint.options_from)
				? {
						lookupReads: answersRead(hint.options_from.with),
						lookupCached: typeof hint.options_from.cache === 'string'
					}
				: {}),
			...(typeof field.pattern === 'string' ? { pattern: field.pattern } : {}),
			...(kind === 'slider'
				? {
						min: num(field.minimum) ?? 0,
						max: num(field.maximum) ?? 100,
						step: num(hint.step) ?? (field.type === 'integer' ? 1 : undefined)
					}
				: {})
		};
	});
}

/** Answers ready to submit: empty optional fields left out, numbers typed. */
export function answersOf(
	fields: Field[],
	values: Record<string, unknown>
): Record<string, unknown> {
	const out: Record<string, unknown> = {};
	const shown = shownFields(fields, values);
	for (const field of fields) {
		if (!shown.has(field.name) || isDisplay(field.kind)) continue;
		const value = values[field.name];
		if (value === undefined || value === '' || value === null) continue;
		if (field.kind === 'number' || field.kind === 'integer' || field.kind === 'slider') {
			const n = Number(value);
			out[field.name] = Number.isNaN(n) ? value : n;
		} else if (field.kind === 'multiselect') {
			if (Array.isArray(value) && value.length) out[field.name] = value;
		} else {
			out[field.name] = value;
		}
	}
	return out;
}

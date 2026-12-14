/**
 * The form builder's model: a list of fields that converts to and from a
 * form's JSON Schema and UI hints. Schema details the builder doesn't edit
 * (e.g. `minLength`, `pattern`) are kept as they were.
 */
import { PHONE_PATTERN, fieldsOf, isDisplay, type FieldKind, type Tone } from '@usehuxley/ui';

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);

export interface BuilderField {
	name: string;
	label: string;
	kind: FieldKind;
	required: boolean;
	help: string;
	placeholder: string;
	options: string[];
	/** Shown only when another field's answer is one of `values`. */
	showIf: { field: string; values: string } | null;
	/** Choices looked up through a read-only integration action. */
	lookup: Lookup | null;
	/** The rest of the field's schema, kept as it was. */
	extra: Obj;
	/** Hints the builder doesn't edit, kept as they were. */
	hintExtra?: Obj;
	/** A slider's range and step (no step: any value). */
	min?: number;
	max?: number;
	step?: number | null;
	/** A callout's look. */
	tone?: Tone;
}

export interface Lookup {
	action: string;
	connection: string;
	items: string;
	value: string;
	label: string;
	/** `with` and anything else, kept as it was. */
	extra: Obj;
}

/** Hint keys the builder sets; others are kept. */
const MANAGED_HINTS = [
	'widget',
	'help',
	'placeholder',
	'show_if',
	'options_from',
	'step',
	'display',
	'title',
	'text',
	'tone'
];
const text = (v: unknown) => (typeof v === 'string' ? v : '');
const shownValue = (v: unknown) => (typeof v === 'string' ? v : JSON.stringify(v));

function lookupOf(v: unknown): Lookup | null {
	if (!isObj(v)) return null;
	const { action, connection, items, value, label, ...extra } = v;
	return {
		action: text(action),
		connection: text(connection),
		items: text(items),
		value: text(value),
		label: text(label),
		extra
	};
}

/** The builder's text of values ("a, b") as `show_if` values, typed for the field they test. */
function ruleValues(values: string, kind: FieldKind | undefined): unknown[] {
	return values
		.split(',')
		.map((v) => v.trim())
		.filter(Boolean)
		.map((v) => {
			if (kind === 'boolean' || kind === 'switch') return v === 'true' || v === 'yes';
			if (kind === 'number' || kind === 'integer' || kind === 'slider')
				return Number.isNaN(Number(v)) ? v : Number(v);
			return v;
		});
}

export const KINDS: { value: FieldKind; label: string }[] = [
	{ value: 'text', label: 'Text' },
	{ value: 'textarea', label: 'Long text' },
	{ value: 'email', label: 'Email' },
	{ value: 'secret', label: 'Secret (password)' },
	{ value: 'number', label: 'Number' },
	{ value: 'integer', label: 'Whole number' },
	{ value: 'date', label: 'Date' },
	{ value: 'datetime', label: 'Date and time' },
	{ value: 'boolean', label: 'Checkbox' },
	{ value: 'select', label: 'Choice' },
	{ value: 'multiselect', label: 'Multiple choice' }
];

/** The kinds of question the form designer offers. */
export const QUESTION_KINDS: { value: FieldKind; label: string }[] = [
	{ value: 'text', label: 'Text' },
	{ value: 'textarea', label: 'Long text' },
	{ value: 'email', label: 'Email' },
	{ value: 'phone', label: 'Phone number' },
	{ value: 'url', label: 'URL' },
	{ value: 'secret', label: 'Secret (password)' },
	{ value: 'number', label: 'Number' },
	{ value: 'integer', label: 'Whole number' },
	{ value: 'slider', label: 'Slider' },
	{ value: 'date', label: 'Date' },
	{ value: 'datetime', label: 'Date and time' },
	{ value: 'time', label: 'Time' },
	{ value: 'boolean', label: 'Checkbox' },
	{ value: 'switch', label: 'Switch' },
	{ value: 'select', label: 'Choice' },
	{ value: 'multiselect', label: 'Multiple choice' }
];

/** What the form designer can show between questions. */
export const DISPLAY_KIND_OPTIONS: { value: FieldKind; label: string }[] = [
	{ value: 'header', label: 'Header' },
	{ value: 'divider', label: 'Divider' },
	{ value: 'callout', label: 'Callout' }
];

/** Keys the builder sets; everything else in a field's schema is kept. */
const MANAGED = ['type', 'format', 'enum', 'items', 'title', 'uniqueItems', 'writeOnly'];
/** …and for a slider, its range too. */
const SLIDER_MANAGED = [...MANAGED, 'minimum', 'maximum'];

export const hasOptions = (kind: FieldKind) => kind === 'select' || kind === 'multiselect';

/** The builder's fields for a form's schema and UI hints. */
export function builderFieldsOf(schema: unknown, ui: unknown): BuilderField[] {
	const props = isObj(schema) && isObj(schema.properties) ? schema.properties : {};
	const hintsOf: Obj = isObj(ui) ? ui : {};
	return fieldsOf(schema, ui).map((f) => {
		const ownValue = isDisplay(f.kind) ? undefined : props[f.name];
		const own: Obj = isObj(ownValue) ? ownValue : {};
		const managed = f.kind === 'slider' ? SLIDER_MANAGED : MANAGED;
		const extra = Object.fromEntries(Object.entries(own).filter(([k]) => !managed.includes(k)));
		const hintValue = hintsOf[f.name];
		const hints: Obj = isObj(hintValue) ? hintValue : {};
		// Help shown from `description` stays there unless a hint overrides it.
		const help = typeof hints.help === 'string' ? hints.help : '';
		const hintExtra = Object.fromEntries(
			Object.entries(hints).filter(([k]) => !MANAGED_HINTS.includes(k))
		);
		const rule = f.showIf;
		const values = rule
			? 'equals' in rule
				? shownValue(rule.equals)
				: (rule.in ?? []).map(shownValue).join(', ')
			: '';
		return {
			name: f.name,
			label:
				!isDisplay(f.kind) && f.label === f.name && typeof own.title !== 'string' ? '' : f.label,
			kind: f.kind,
			required: f.required,
			help: isDisplay(f.kind) ? (f.help ?? '') : help,
			placeholder: f.placeholder ?? '',
			options: f.options,
			showIf: rule ? { field: rule.field, values } : null,
			lookup: lookupOf(hints.options_from),
			extra,
			hintExtra,
			...(f.kind === 'slider' ? { min: f.min ?? 0, max: f.max ?? 100, step: f.step ?? null } : {}),
			...(f.tone ? { tone: f.tone } : {})
		};
	});
}

/** Whether a slider's range and step are all whole numbers. */
const wholeSlider = (f: BuilderField) =>
	[f.min ?? 0, f.max ?? 100].every(Number.isInteger) &&
	f.step !== null &&
	f.step !== undefined &&
	Number.isInteger(f.step);

function propertyOf(field: BuilderField): Obj {
	const managed = field.kind === 'slider' ? SLIDER_MANAGED : MANAGED;
	const out: Obj = Object.fromEntries(
		Object.entries(field.extra).filter(([k]) => !managed.includes(k))
	);
	// The phone pattern goes with the kind.
	if (field.kind !== 'phone' && out.pattern === PHONE_PATTERN) delete out.pattern;
	if (field.label.trim()) out.title = field.label.trim();
	const options = field.options.map((o) => o.trim()).filter(Boolean);
	switch (field.kind) {
		case 'boolean':
		case 'number':
		case 'integer':
			out.type = field.kind;
			break;
		case 'switch':
			out.type = 'boolean';
			break;
		case 'slider':
			Object.assign(out, {
				type: wholeSlider(field) ? 'integer' : 'number',
				minimum: field.min ?? 0,
				maximum: field.max ?? 100
			});
			break;
		case 'time':
			Object.assign(out, { type: 'string', format: 'time' });
			break;
		case 'url':
			Object.assign(out, { type: 'string', format: 'uri' });
			break;
		case 'phone':
			Object.assign(out, { type: 'string', pattern: out.pattern ?? PHONE_PATTERN });
			break;
		case 'email':
			Object.assign(out, { type: 'string', format: 'email' });
			break;
		case 'secret':
			Object.assign(out, { type: 'string', writeOnly: true });
			break;
		case 'date':
			Object.assign(out, { type: 'string', format: 'date' });
			break;
		case 'datetime':
			Object.assign(out, { type: 'string', format: 'date-time' });
			break;
		case 'select':
			Object.assign(out, field.lookup ? { type: 'string' } : { type: 'string', enum: options });
			break;
		case 'multiselect':
			Object.assign(out, {
				type: 'array',
				items: field.lookup ? { type: 'string' } : { type: 'string', enum: options },
				uniqueItems: true
			});
			break;
		default:
			out.type = 'string';
	}
	return out;
}

/** A field's `show_if` hint, if it has one. */
function showIfHint(field: BuilderField, fields: BuilderField[]): Obj | undefined {
	if (!field.showIf?.field) return undefined;
	const target = fields.find((f) => f.name === field.showIf?.field);
	const values = ruleValues(field.showIf.values, target?.kind);
	return values.length === 1
		? { field: field.showIf.field, equals: values[0] }
		: values.length > 1
			? { field: field.showIf.field, in: values }
			: { field: field.showIf.field };
}

/** The JSON Schema and UI hints for the builder's fields. */
export function definitionOf(
	fields: BuilderField[],
	previousUi: unknown = {}
): { schema: Obj; ui: Obj } {
	const properties: Obj = {};
	const required: string[] = [];
	// Hints for fields the builder doesn't know about are kept.
	const ui: Obj = {};
	// (Not headers and the like: a removed one is gone.)
	if (isObj(previousUi)) {
		for (const [k, v] of Object.entries(previousUi)) {
			if (k === 'order' || fields.some((f) => f.name === k)) continue;
			if (isObj(v) && 'display' in v) continue;
			ui[k] = v;
		}
	}
	for (const field of fields) {
		if (isDisplay(field.kind)) {
			const hint: Obj = { ...field.hintExtra, display: field.kind };
			if (field.kind !== 'divider') {
				if (field.label.trim()) hint.title = field.label.trim();
				if (field.help.trim()) hint.text = field.help.trim();
			}
			if (field.kind === 'callout') hint.tone = field.tone ?? 'info';
			const rule = showIfHint(field, fields);
			if (rule) hint.show_if = rule;
			ui[field.name] = hint;
			continue;
		}
		properties[field.name] = propertyOf(field);
		if (field.required) required.push(field.name);
		const hint: Obj = { ...field.hintExtra };
		if (['textarea', 'phone', 'switch', 'slider'].includes(field.kind)) hint.widget = field.kind;
		if (field.kind === 'slider' && field.step) hint.step = field.step;
		if (field.help.trim()) hint.help = field.help.trim();
		if (field.placeholder.trim()) hint.placeholder = field.placeholder.trim();
		const rule = showIfHint(field, fields);
		if (rule) hint.show_if = rule;
		if (field.lookup && hasOptions(field.kind)) {
			const l = field.lookup;
			const lookup: Obj = { ...l.extra, action: l.action.trim() };
			for (const [k, v] of [
				['connection', l.connection],
				['items', l.items],
				['value', l.value],
				['label', l.label]
			] as const) {
				if (v.trim()) lookup[k] = v.trim();
			}
			hint.options_from = lookup;
		}
		if (Object.keys(hint).length) ui[field.name] = hint;
		else delete ui[field.name];
	}
	ui.order = [...new Set(fields.map((f) => f.name))];
	const schema: Obj = { type: 'object', properties };
	if (required.length) schema.required = required;
	return { schema, ui };
}

/** A field name made from a label: `Start date` → `start_date`. */
export function nameFrom(label: string, taken: string[]): string {
	const base =
		label
			.toLowerCase()
			.normalize('NFKD')
			.replace(/[^a-z0-9]+/g, '_')
			.replace(/^_+|_+$/g, '')
			.replace(/^(\d)/, 'f_$1') || 'field';
	let name = base;
	for (let i = 2; taken.includes(name); i++) name = `${base}_${i}`;
	return name;
}

/** Problems that would stop the form saving, by field index. */
export function problemsOf(fields: BuilderField[]): Map<number, string> {
	const problems = new Map<number, string>();
	fields.forEach((f, i) => {
		const target = fields.find((g) => g.name === f.showIf?.field);
		if (!/^[a-z][a-z0-9_]{0,63}$/.test(f.name)) {
			problems.set(i, 'The name needs lowercase letters, digits and underscores.');
		} else if (f.name === 'order') {
			problems.set(i, 'The name “order” is taken: choose another.');
		} else if (fields.findIndex((g) => g.name === f.name) !== i) {
			problems.set(i, 'Another field has this name.');
		} else if (f.kind === 'header' && !f.label.trim()) {
			problems.set(i, 'Give the header a title.');
		} else if (f.kind === 'callout' && !f.help.trim()) {
			problems.set(i, 'Write what the callout says.');
		} else if (f.kind === 'slider' && !((f.min ?? 0) < (f.max ?? 100))) {
			problems.set(i, 'The slider’s lowest value needs to be below its highest.');
		} else if (f.kind === 'slider' && f.step !== null && f.step !== undefined && !(f.step > 0)) {
			problems.set(i, 'The step needs to be more than 0.');
		} else if (f.showIf && target && isDisplay(target.kind)) {
			problems.set(i, 'Choose a question for when to show this one.');
		} else if (
			hasOptions(f.kind) &&
			f.lookup &&
			!/^[^/\s]+\/[^/\s]+$/.test(f.lookup.action.trim())
		) {
			problems.set(i, 'The action is <integration>/<action>.');
		} else if (hasOptions(f.kind) && !f.lookup && !f.options.some((o) => o.trim())) {
			problems.set(i, 'Add at least one choice.');
		} else if (
			f.showIf &&
			(f.showIf.field === f.name || !fields.some((g) => g.name === f.showIf?.field))
		) {
			problems.set(i, 'Choose another field for when to show this one.');
		}
	});
	return problems;
}

/** A new field of a kind, named so it doesn't clash; choices get two to start. */
export function newField(kind: FieldKind, taken: string[]): BuilderField {
	return {
		name: nameFrom(isDisplay(kind) ? kind : 'field', taken),
		label: '',
		kind,
		required: false,
		help: '',
		placeholder: '',
		options: hasOptions(kind) ? ['Option 1', 'Option 2'] : [],
		showIf: null,
		lookup: null,
		extra: {},
		...(kind === 'slider' ? { min: 0, max: 100, step: 1 } : {}),
		...(kind === 'callout' ? { tone: 'info' } : {})
	};
}

/**
 * Moves the field at `from` so it sits before what's at `to` now (`to` is
 * a gap: 0 is the start, `fields.length` the end). Returns where it went.
 */
export function moveField(fields: BuilderField[], from: number, to: number): number {
	if (from < 0 || from >= fields.length) return from;
	const target = Math.max(0, Math.min(fields.length, to));
	const [field] = fields.splice(from, 1);
	const at = target > from ? target - 1 : target;
	fields.splice(at, 0, field);
	return at;
}

/** A copy of a field, after it, with a name of its own. */
export function duplicateField(fields: BuilderField[], i: number): number {
	// Through JSON: a field is plain data, and it may be a state proxy.
	const copy = JSON.parse(JSON.stringify(fields[i])) as BuilderField;
	// `team_2` copies as `team_3`, not `team_2_2`.
	copy.name = nameFrom(
		copy.name.replace(/_\d+$/, ''),
		fields.map((f) => f.name)
	);
	if (copy.label) copy.label = `${copy.label} (copy)`;
	fields.splice(i + 1, 0, copy);
	return i + 1;
}

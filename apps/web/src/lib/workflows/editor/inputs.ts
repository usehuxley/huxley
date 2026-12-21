/**
 * The workflow's inputs as the Start panel edits them: `spec.inputs`, a JSON
 * Schema of type `object`, one property per input. Only the keywords below
 * are edited; anything else on an input (`minimum`, `format`, `items`…) is
 * kept as it is.
 */
import { isStep, type Step } from './catalog.ts';

export const INPUT_TYPES = [
	{ value: 'string', label: 'Text' },
	{ value: 'number', label: 'Number' },
	{ value: 'integer', label: 'Whole number' },
	{ value: 'boolean', label: 'Yes or no' },
	{ value: 'array', label: 'List' },
	{ value: 'object', label: 'Object' }
] as const;

export type InputType = (typeof INPUT_TYPES)[number]['value'];

export interface InputRow {
	name: string;
	/** The input's own schema (a live part of the document). */
	schema: Step;
	required: boolean;
}

/** Input names expressions can read as `inputs.<name>`. */
export const NAME_PATTERN = /^[A-Za-z_][A-Za-z0-9_]*$/;

/**
 * Whether Design can edit these inputs: none yet, or an object schema whose
 * inputs are schemas themselves. Anything else is left to Code.
 */
export function editable(inputs: unknown): boolean {
	if (inputs === undefined) return true;
	if (!isStep(inputs) || inputs.type !== 'object') return false;
	const { properties, required } = inputs;
	if (properties !== undefined && !isStep(properties)) return false;
	if (properties && !Object.values(properties).every(isStep)) return false;
	return (
		required === undefined ||
		(Array.isArray(required) && required.every((r) => typeof r === 'string'))
	);
}

function properties(spec: Step): Step | undefined {
	const inputs = spec.inputs;
	return isStep(inputs) && isStep(inputs.properties) ? inputs.properties : undefined;
}

function requiredList(spec: Step): string[] {
	const inputs = spec.inputs;
	return isStep(inputs) && Array.isArray(inputs.required) ? (inputs.required as string[]) : [];
}

export function inputRows(spec: Step): InputRow[] {
	const props = properties(spec) ?? {};
	const required = requiredList(spec);
	return Object.entries(props)
		.filter(([, schema]) => isStep(schema))
		.map(([name, schema]) => ({ name, schema: schema as Step, required: required.includes(name) }));
}

/** Adds a text input with an unused name; returns the name. */
export function addInput(spec: Step): string {
	if (!isStep(spec.inputs)) spec.inputs = { type: 'object', properties: {} };
	const inputs = spec.inputs as Step;
	if (!isStep(inputs.properties)) inputs.properties = {};
	const props = inputs.properties as Step;
	let n = 1;
	while (`input_${n}` in props) n++;
	const name = `input_${n}`;
	props[name] = { type: 'string' };
	return name;
}

/** Renames an input, keeping its place; returns why not, if it can't. */
export function renameInput(spec: Step, from: string, to: string): string | null {
	const props = properties(spec);
	if (!props || !(from in props)) return null;
	if (to === from) return null;
	if (!NAME_PATTERN.test(to)) {
		return 'Use letters, digits and underscores, not starting with a digit';
	}
	if (to in props) return 'Another input has this name';
	const renamed = Object.fromEntries(
		Object.entries(props).map(([name, schema]) => [name === from ? to : name, schema])
	);
	const inputs = spec.inputs as Step;
	inputs.properties = renamed;
	if (Array.isArray(inputs.required)) {
		inputs.required = (inputs.required as string[]).map((r) => (r === from ? to : r));
	}
	return null;
}

/** Removes an input; with none left, removes the inputs altogether. */
export function removeInput(spec: Step, name: string): void {
	const props = properties(spec);
	if (!props) return;
	delete props[name];
	setRequired(spec, name, false);
	const inputs = spec.inputs as Step;
	const rest = Object.keys(inputs).filter((k) => !['type', 'properties', 'required'].includes(k));
	if (Object.keys(props).length === 0 && rest.length === 0) delete spec.inputs;
}

export function setRequired(spec: Step, name: string, on: boolean): void {
	const inputs = spec.inputs;
	if (!isStep(inputs)) return;
	const list = requiredList(spec).filter((r) => r !== name);
	if (on) list.push(name);
	if (list.length > 0) inputs.required = list;
	else delete inputs.required;
}

/** Whether a value fits a type, for keeping a default or allowed values. */
function fits(type: InputType, value: unknown): boolean {
	switch (type) {
		case 'string':
			return typeof value === 'string';
		case 'number':
			return typeof value === 'number';
		case 'integer':
			return Number.isInteger(value);
		case 'boolean':
			return typeof value === 'boolean';
		case 'array':
			return Array.isArray(value);
		case 'object':
			return isStep(value);
	}
}

/** Changes an input's type, dropping a default or allowed values that no longer fit. */
export function setType(schema: Step, type: InputType): void {
	schema.type = type;
	if (schema.default !== undefined && !fits(type, schema.default)) delete schema.default;
	if (
		Array.isArray(schema.enum) &&
		(!enumerable(type) || !schema.enum.every((v: unknown) => fits(type, v)))
	) {
		delete schema.enum;
	}
}

export function inputType(schema: Step): InputType | undefined {
	return INPUT_TYPES.find((t) => t.value === schema.type)?.value;
}

/** Types that can have a list of allowed values in the panel. */
export function enumerable(type: InputType | undefined): boolean {
	return type === 'string' || type === 'number' || type === 'integer';
}

/** A value as the panel shows it: text as it is, anything else as JSON. */
export function valueText(value: unknown): string {
	if (value === undefined) return '';
	return typeof value === 'string' ? value : JSON.stringify(value);
}

/** A typed value from the panel's text; `undefined` for none. */
export function parseValue(
	type: InputType | undefined,
	raw: string
): { value?: unknown; error?: string } {
	const text = type === 'string' ? raw : raw.trim();
	if (text === '') return {};
	switch (type) {
		case 'string':
			return { value: raw };
		case 'number':
		case 'integer': {
			const n = Number(text);
			if (!Number.isFinite(n)) return { error: 'Not a number' };
			if (type === 'integer' && !Number.isInteger(n)) return { error: 'Not a whole number' };
			return { value: n };
		}
		case 'boolean':
			if (text === 'true' || text === 'false') return { value: text === 'true' };
			return { error: 'Use true or false' };
		default: {
			try {
				const value: unknown = JSON.parse(text);
				if (type && !fits(type, value)) {
					return { error: type === 'array' ? 'Not a JSON list' : 'Not a JSON object' };
				}
				return { value };
			} catch {
				return { error: 'Not valid JSON' };
			}
		}
	}
}

/** Allowed values from comma-separated text, typed; `undefined` for any. */
export function parseChoices(
	type: InputType | undefined,
	raw: string
): { value?: unknown[]; error?: string } {
	const parts = raw
		.split(',')
		.map((p) => p.trim())
		.filter(Boolean);
	if (parts.length === 0) return {};
	if (type === 'string') return { value: parts };
	const values: unknown[] = [];
	for (const part of parts) {
		const parsed = parseValue(type, part);
		if (parsed.error) return { error: `${part}: ${parsed.error}` };
		values.push(parsed.value);
	}
	return { value: values };
}

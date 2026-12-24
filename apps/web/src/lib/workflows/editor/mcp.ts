/**
 * An MCP tool's input schema as fields for Call an MCP tool (ADR-137):
 * one per top-level property, required ones first. Values may always be
 * expressions (`{{ … }}`), so every field edits text and turns it into
 * the property's type when it's a plain value.
 */

export type ArgumentKind = 'string' | 'number' | 'integer' | 'boolean' | 'json';

export interface ArgumentField {
	name: string;
	/** The property's title, or its name. */
	label: string;
	kind: ArgumentKind;
	required: boolean;
	description?: string;
	/** The allowed values, for an `enum` of strings. */
	options?: string[];
}

/** Most fields shown; a bigger schema is edited as JSON. */
export const MAX_FIELDS = 40;

type Schema = Record<string, unknown>;

const isObject = (v: unknown): v is Schema =>
	typeof v === 'object' && v !== null && !Array.isArray(v);

function kindOf(property: Schema): ArgumentKind {
	let type = property.type;
	// `["string", "null"]`: an optional string.
	if (Array.isArray(type)) type = type.find((t) => t !== 'null');
	switch (type) {
		case 'string':
		case 'number':
		case 'integer':
		case 'boolean':
			return type;
		default:
			return 'json';
	}
}

/** The fields for a tool's input schema (none if it has no properties). */
export function argumentFields(schema: unknown): ArgumentField[] {
	if (!isObject(schema) || !isObject(schema.properties)) return [];
	const required = new Set(
		Array.isArray(schema.required) ? schema.required.filter((r) => typeof r === 'string') : []
	);
	const fields = Object.entries(schema.properties)
		.filter((entry): entry is [string, Schema] => isObject(entry[1]))
		.map(([name, property]): ArgumentField => {
			const kind = kindOf(property);
			const options =
				Array.isArray(property.enum) && property.enum.every((v) => typeof v === 'string')
					? property.enum
					: undefined;
			return {
				name,
				label: typeof property.title === 'string' && property.title ? property.title : name,
				kind,
				required: required.has(name),
				description: typeof property.description === 'string' ? property.description : undefined,
				options: kind === 'string' ? options : undefined
			};
		});
	if (fields.length > MAX_FIELDS) return [];
	return [...fields.filter((f) => f.required), ...fields.filter((f) => !f.required)];
}

/** A value as the field shows it. */
export function toText(value: unknown, kind: ArgumentKind): string {
	if (value === undefined || value === null) return '';
	if (typeof value === 'string') return value;
	if (typeof value === 'number' || typeof value === 'boolean') {
		return kind === 'json' ? JSON.stringify(value) : String(value);
	}
	return JSON.stringify(value, null, 2);
}

/** What a field's text means: an expression stays text; a plain value
 * becomes the property's type when it reads as one. Empty is left out. */
export function fromText(text: string, kind: ArgumentKind): unknown {
	const trimmed = text.trim();
	if (trimmed === '') return undefined;
	if (trimmed.includes('{{')) return trimmed;
	switch (kind) {
		case 'string':
			return text;
		case 'number':
		case 'integer': {
			const n = Number(trimmed);
			return Number.isFinite(n) && (kind === 'number' || Number.isInteger(n)) ? n : trimmed;
		}
		case 'boolean':
			return trimmed === 'true' ? true : trimmed === 'false' ? false : trimmed;
		case 'json':
			try {
				return JSON.parse(trimmed) as unknown;
			} catch {
				return trimmed;
			}
	}
}

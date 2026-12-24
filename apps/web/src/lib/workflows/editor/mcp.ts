/**
 * An MCP tool's input schema as fields for Call an MCP Server (ADR-137):
 * one per top-level property, required ones first. Values may always be
 * expressions (`{{ … }}`), so every field edits text and turns it into
 * the property's type when it's a plain value.
 */

import type { McpPrompt, McpToolList } from './context.ts';
import type { Suggestion } from './suggest.ts';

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

/** What an MCP step uses: a tool (the default), a resource or a prompt. */
export type McpUse = 'tool' | 'resource' | 'prompt';

/** Which of `tool`, `resource` and `prompt` a step has. */
export function useOf(step: Record<string, unknown>): McpUse {
	if (typeof step.resource === 'string') return 'resource';
	if (typeof step.prompt === 'string') return 'prompt';
	return 'tool';
}

/** Where a server's list is kept in `EditorContext.mcpLists`. */
export function mcpListKey(server: string, connection: string | undefined): string {
	return `${server}/${connection ?? ''}`;
}

/** A prompt's arguments as fields: text, required ones first. */
export function promptFields(prompt: McpPrompt | undefined): ArgumentField[] {
	const fields = (prompt?.arguments ?? [])
		.filter((a) => typeof a.name === 'string' && a.name)
		.map((a): ArgumentField => ({
			name: a.name,
			label: a.name,
			kind: 'string',
			required: Boolean(a.required),
			description: a.description
		}));
	return [...fields.filter((f) => f.required), ...fields.filter((f) => !f.required)];
}

/** Properties of an object schema, two levels deep, as `a` and `a.b`. */
function properties(schema: unknown, prefix: string, depth: number, out: Suggestion[]) {
	if (!isObject(schema) || !isObject(schema.properties) || depth === 0) return;
	for (const [name, property] of Object.entries(schema.properties)) {
		if (!/^[A-Za-z_]\w*$/.test(name) || !isObject(property)) continue;
		const path = `${prefix}.${name}`;
		const detail =
			typeof property.description === 'string' && property.description
				? property.description
				: typeof property.title === 'string' && property.title
					? property.title
					: 'Structured result';
		out.push({ label: path, detail });
		properties(property, path, depth - 1, out);
	}
}

/**
 * What an expression can read from an MCP step's output (ADR-141): what
 * every such step gives, and for a tool with an `outputSchema`, the fields
 * of its structured result.
 */
export function mcpOutputNames(
	id: string,
	step: Record<string, unknown>,
	list: McpToolList | undefined
): Suggestion[] {
	const out = `steps.${id}.output`;
	switch (useOf(step)) {
		case 'resource':
			return [
				{ label: `${out}.text`, detail: "The resource's text" },
				{ label: `${out}.contents`, detail: 'Its contents, as the server sent them' }
			];
		case 'prompt':
			return [
				{ label: `${out}.text`, detail: "The prompt's text" },
				{ label: `${out}.messages`, detail: 'Its messages' },
				{ label: `${out}.description`, detail: 'What the prompt is for' }
			];
		case 'tool': {
			const names: Suggestion[] = [
				{ label: `${out}.text`, detail: "The tool's text" },
				{ label: `${out}.structured`, detail: 'Its structured result' },
				{ label: `${out}.content`, detail: 'Its content blocks' }
			];
			const tool = list?.tools.find((t) => t.name === step.tool);
			properties(tool?.outputSchema, `${out}.structured`, 2, names);
			return names;
		}
	}
}

/** The `[server, connection]` of every MCP step in a document. */
export function mcpStepsIn(document: unknown): [string, string | undefined][] {
	const found = new Map<string, [string, string | undefined]>();
	const visit = (value: unknown) => {
		if (Array.isArray(value)) value.forEach(visit);
		else if (isObject(value)) {
			if (value.type === 'mcp.call' && typeof value.server === 'string' && value.server) {
				const connection = typeof value.connection === 'string' ? value.connection : undefined;
				found.set(mcpListKey(value.server, connection), [value.server, connection]);
			}
			Object.values(value).forEach(visit);
		}
	};
	visit(document);
	return [...found.values()];
}

/** The output names for a visible step, if it's an MCP step. */
export function mcpOutputsFor(lists: Record<string, McpToolList> | undefined) {
	return (id: string, step: Record<string, unknown>): Suggestion[] => {
		if (step.type !== 'mcp.call' || typeof step.server !== 'string') return [];
		const connection = typeof step.connection === 'string' ? step.connection : undefined;
		return mcpOutputNames(id, step, lists?.[mcpListKey(step.server, connection)]);
	};
}

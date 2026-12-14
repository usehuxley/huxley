/**
 * A form's definition as the editor's YAML view shows it (ADR-130): its
 * `schema` and `ui`, the `spec` of its file.
 */
import { parse, stringify } from 'yaml';

/** The definition as YAML: `schema` first, then `ui`. */
export function formYaml(schema: unknown, ui: unknown): string {
	return stringify({ schema: schema ?? {}, ui: ui ?? {} }, { lineWidth: 0 });
}

const isMap = (v: unknown): v is Record<string, unknown> =>
	typeof v === 'object' && v !== null && !Array.isArray(v);

/** The schema and hints in the YAML, if it reads as a map with a `schema` map. */
export function specOf(text: string): { schema: unknown; ui: unknown } | undefined {
	try {
		const doc: unknown = parse(text, { maxAliasCount: 100 });
		if (!isMap(doc) || !isMap(doc.schema)) return undefined;
		return { schema: doc.schema, ui: isMap(doc.ui) ? doc.ui : {} };
	} catch {
		return undefined;
	}
}

/**
 * What an assistant's form tool call (`create_form_draft`,
 * `update_form_draft`) asks for, as a form to preview instead of its JSON.
 */
import { fieldsOf } from '@usehuxley/ui';

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);
const text = (v: unknown) => (typeof v === 'string' && v.trim() ? v.trim() : null);

/** Tools whose calls carry a form's schema and UI hints. */
const FORM_TOOLS = new Set(['create_form_draft', 'update_form_draft']);

export interface FormPreview {
	schema: Obj;
	ui: Obj;
	/** The form's name and description, when the call gives them. */
	name: string | null;
	description: string | null;
	/** The call leaves the form's UI hints as they are (it gives none). */
	keepsUi: boolean;
}

/**
 * The form a call would save: `null` for a call of another tool, `invalid`
 * for a form call whose definition can't be drawn (no fields, or not
 * objects where the schema needs them).
 */
export function formPreviewOf(name: string, input: unknown): FormPreview | 'invalid' | null {
	if (!FORM_TOOLS.has(name)) return null;
	if (!isObj(input)) return 'invalid';
	const { schema, ui } = input;
	if (!isObj(schema) || !isObj(schema.properties)) return 'invalid';
	if (!Object.values(schema.properties).every(isObj)) return 'invalid';
	if (ui !== undefined && ui !== null && !isObj(ui)) return 'invalid';
	const hints = isObj(ui) ? ui : {};
	if (fieldsOf(schema, hints).length === 0) return 'invalid';
	return {
		schema,
		ui: hints,
		name: text(input.name),
		description: text(input.description),
		keepsUi: name === 'update_form_draft' && !isObj(ui)
	};
}

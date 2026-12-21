/**
 * Changing a dataset's columns (sc-200): what a person edited, as the
 * API's definition and renames, and what the change does to existing
 * values.
 */

export const COLUMN_TYPES = [
	'text',
	'integer',
	'number',
	'boolean',
	'timestamp',
	'date',
	'json',
	'uuid'
] as const;
export type ColumnType = (typeof COLUMN_TYPES)[number];

export interface Column {
	name: string;
	type: ColumnType;
}

/** A column as edited: `from` is its name when loaded, empty for a new one. */
export interface EditedColumn {
	from: string;
	name: string;
	type: ColumnType;
	key: boolean;
}

export interface ColumnPlan {
	columns: Column[];
	primaryKey: string[];
	/** Old name → new name: values stay. */
	renames: Record<string, string>;
	added: string[];
	/** Dropped with their values. */
	removed: string[];
	/** Existing columns whose type changes: `{ name, from, to }`. */
	retyped: { name: string; from: ColumnType; to: ColumnType }[];
}

export const asColumnType = (value: unknown): ColumnType =>
	(COLUMN_TYPES as readonly unknown[]).includes(value) ? (value as ColumnType) : 'text';

/** The edit form's rows: `columnFrom`, `columnName`, `columnType`, `columnKey` (row indexes). */
export function editedFromForm(form: FormData): EditedColumn[] {
	const text = (name: string) => form.getAll(name).map((v) => (typeof v === 'string' ? v : ''));
	const from = text('columnFrom');
	const types = text('columnType');
	const keys = new Set(text('columnKey'));
	return text('columnName').map((name, i) => ({
		from: from[i]?.trim() ?? '',
		name: name.trim(),
		type: asColumnType(types[i]),
		key: keys.has(String(i))
	}));
}

/** What the edited rows (blank names left out) do to the `current` columns. */
export function planColumns(current: Column[], edited: EditedColumn[]): ColumnPlan {
	const rows = edited.filter((c) => c.name);
	const before = new Map(current.map((c) => [c.name, c.type]));
	const kept = new Set(rows.map((c) => c.from).filter((from) => before.has(from)));
	const renames: Record<string, string> = {};
	const added: string[] = [];
	const retyped: ColumnPlan['retyped'] = [];
	for (const row of rows) {
		const was = before.get(row.from);
		if (!was) {
			added.push(row.name);
			continue;
		}
		if (row.name !== row.from) renames[row.from] = row.name;
		if (row.type !== was) retyped.push({ name: row.name, from: was, to: row.type });
	}
	return {
		columns: rows.map((c) => ({ name: c.name, type: c.type })),
		primaryKey: rows.filter((c) => c.key).map((c) => c.name),
		renames,
		added,
		removed: current.map((c) => c.name).filter((name) => !kept.has(name)),
		retyped
	};
}

/** Whether a plan can lose or refuse existing values, so it's confirmed first. */
export const isDestructive = (plan: ColumnPlan): boolean =>
	plan.removed.length > 0 || plan.retyped.length > 0;

/**
 * The fields a record report's template can use (sc-253, sc-254): the
 * record's, from a made-up one of its kind, and what every report sees of
 * the organization it's for, the provider sending it and the branding.
 */
export interface ContextField {
	/** Where it is, e.g. `record.lines[].description`. */
	path: string;
	/** What to write for it, e.g. `{{ record.number }}` or, in a table's rows, `{{ row.amount }}`. */
	copy: string;
	/** A sample value. */
	example: string;
}

const ORG = [
	['name', 'Northwind Traders'],
	['address', '12 Harbour Street… (one line each with | lines)'],
	['addressLines', 'A list: the address, a line each'],
	['phone', '+1 503 555 0142'],
	['website', 'https://northwind.example']
] as const;

const OTHER: ContextField[] = [
	...ORG.map(([k, example]) => ({ path: `org.${k}`, copy: `{{ org.${k} }}`, example })),
	...ORG.map(([k]) => ({
		path: `provider.${k}`,
		copy: `{{ provider.${k} }}`,
		example: 'Yours: the provider organization sending it'
	})),
	{ path: 'brand.name', copy: '{{ brand.name }}', example: 'From the branding settings' },
	{ path: 'brand.logo', copy: '{{ brand.logo }}', example: 'For an Image block' },
	{ path: 'brand.accentColor', copy: '{{ brand.accentColor }}', example: '#4f46e5' },
	{ path: 'now', copy: '{{ now | date }}', example: 'When it was made' }
];

function walk(value: unknown, path: string, row: string | null, out: ContextField[]) {
	if (Array.isArray(value)) {
		out.push({ path, copy: path, example: `A list (${value.length} in the sample)` });
		const first: unknown = value[0];
		if (first && typeof first === 'object' && !Array.isArray(first)) {
			walk(first, `${path}[]`, 'row', out);
		}
		return;
	}
	if (value && typeof value === 'object') {
		for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
			walk(v, `${path}.${k}`, row === null ? null : `${row}.${k}`, out);
		}
		return;
	}
	const example =
		typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean'
			? String(value).slice(0, 60)
			: '';
	out.push({ path, copy: `{{ ${row ?? path} }}`, example });
}

/** The fields for a record kind with this sample record (none: no record fields). */
export function contextFields(sample: unknown): ContextField[] {
	const out: ContextField[] = [];
	if (sample && typeof sample === 'object') walk(sample, 'record', null, out);
	return [...out, ...OTHER];
}

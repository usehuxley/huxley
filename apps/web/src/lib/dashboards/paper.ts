/** Where Letter paper is the norm (elsewhere: A4). */
const LETTER = new Set([
	'US',
	'CA',
	'MX',
	'PH',
	'CL',
	'CO',
	'VE',
	'CR',
	'GT',
	'PA',
	'DO',
	'PR',
	'SV'
]);

/** A dashboard PDF's paper from the browser's first language, e.g. `en-US` → Letter. */
export function paperFor(acceptLanguage: string | null): 'a4' | 'letter' {
	const first = (acceptLanguage ?? '').split(',')[0]?.split(';')[0]?.trim() ?? '';
	const region = first.split(/[-_]/)[1]?.toUpperCase() ?? '';
	return LETTER.has(region) ? 'letter' : 'a4';
}

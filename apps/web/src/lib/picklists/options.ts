/** Choices for a picklist dropdown: blank, the list, and the record's own value if it's not on it. */
export function picklistOptions(
	entries: readonly { name: string }[],
	current: string | null | undefined
): { value: string; label: string }[] {
	const names = entries.map((e) => e.name);
	return [
		{ value: '', label: 'None' },
		...(current && !names.includes(current) ? [current] : []).map((n) => ({
			value: n,
			label: `${n} (not on the list)`
		})),
		...names.map((n) => ({ value: n, label: n }))
	];
}

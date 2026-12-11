/**
 * An engine item's key made from its name: lowercase letters, numbers and
 * dashes, starting with a letter, at most 64 characters.
 */
export function keyFromName(name: string): string {
	return name
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, '-')
		.replace(/^-+|-+$/g, '')
		.replace(/^[^a-z]+/, '')
		.slice(0, 64);
}

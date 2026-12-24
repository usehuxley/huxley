/** How you like the clients or providers list laid out (sc-260). */
export type CompanyView = 'list' | 'cards';

/** The UI preference that holds it, one for each list: `clients.view`. */
export const companyViewKey = (kind: 'client' | 'provider') => `${kind}s.view`;

/** Two-letter initials for a company with no logo: "Acme Widgets" → "AW". */
export function initials(name: string): string {
	const words = name
		.split(/[\s\-_.&/]+/)
		.map((w) => w.replace(/[^\p{L}\p{N}]/gu, ''))
		.filter(Boolean);
	if (words.length === 0) return '?';
	if (words.length === 1) return words[0].slice(0, 2).toUpperCase();
	return (words[0][0] + words[1][0]).toUpperCase();
}

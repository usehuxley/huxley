/** Choices and wording for secret links (ADR-148). */

export interface Limits {
	defaultHours: number;
	maxDays: number;
}

const PRESETS: [number, string][] = [
	[1, '1 hour'],
	[4, '4 hours'],
	[24, '1 day'],
	[72, '3 days'],
	[168, '7 days'],
	[336, '14 days'],
	[720, '30 days'],
	[1440, '60 days'],
	[2160, '90 days']
];

/** How long a link may last: the presets within the limit, and the default. */
export function expiryOptions(limits: Limits): { value: string; label: string }[] {
	const max = limits.maxDays * 24;
	const hours = new Set(PRESETS.map(([h]) => h).filter((h) => h <= max));
	hours.add(limits.defaultHours);
	hours.add(max);
	return [...hours].sort((a, b) => a - b).map((h) => ({ value: String(h), label: hoursLabel(h) }));
}

export function hoursLabel(hours: number): string {
	const preset = PRESETS.find(([h]) => h === hours);
	if (preset) return preset[1];
	if (hours % 24 === 0) return `${hours / 24} days`;
	return hours === 1 ? '1 hour' : `${hours} hours`;
}

const ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%*-_=+';

/** A random password: `length` characters, without look-alikes (0/O, 1/l/I). */
export function generatePassword(length = 20): string {
	const out: string[] = [];
	// Rejection sampling, so every character is equally likely.
	const limit = 256 - (256 % ALPHABET.length);
	while (out.length < length) {
		for (const byte of crypto.getRandomValues(new Uint8Array(length * 2))) {
			if (byte < limit && out.length < length) out.push(ALPHABET[byte % ALPHABET.length]);
		}
	}
	return out.join('');
}

/** A link's state, for its badge. */
export function linkState(link: {
	expiredAt?: string | null;
	expiredReason?: string | null;
	expiresAt: string;
}): { label: string; tone: 'success' | 'neutral' | 'warning' } {
	if (!link.expiredAt && new Date(link.expiresAt) > new Date()) {
		return { label: 'Live', tone: 'success' };
	}
	switch (link.expiredReason) {
		case 'views':
			return { label: 'Opened', tone: 'neutral' };
		case 'manual':
			return { label: 'Expired by hand', tone: 'neutral' };
		case 'passphrase':
			return { label: 'Too many wrong passphrases', tone: 'warning' };
		default:
			return { label: 'Expired', tone: 'neutral' };
	}
}

/** A secret request's state (sc-325), for a badge. */
export function requestState(request: { state: string; closedReason?: string | null }): {
	label: string;
	tone: 'success' | 'neutral' | 'warning' | 'info';
} {
	if (request.state === 'open') return { label: 'Waiting', tone: 'info' };
	if (request.state === 'received') return { label: 'Answered', tone: 'success' };
	switch (request.closedReason) {
		case 'saved':
			return { label: 'Saved to the vault', tone: 'neutral' };
		case 'manual':
			return { label: 'Closed', tone: 'neutral' };
		case 'purged':
			return { label: 'Answer deleted', tone: 'warning' };
		default:
			return { label: 'Expired', tone: 'neutral' };
	}
}

/** What an attempt at opening a link came to. */
export const OUTCOMES: Record<string, string> = {
	opened: 'Opened',
	wrong_passphrase: 'Wrong passphrase',
	sign_in_required: 'Not signed in',
	wrong_contact: 'Signed in as someone else'
};

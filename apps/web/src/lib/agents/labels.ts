// How devices and their tasks read, shared by the Agents pages.

export type Tone = 'success' | 'warning' | 'danger' | 'neutral' | 'info';

export const DEVICE_STATUS: Record<string, { label: string; tone: Tone }> = {
	pending: { label: 'Waiting for approval', tone: 'warning' },
	active: { label: 'Active', tone: 'success' },
	quarantined: { label: 'Quarantined', tone: 'danger' },
	revoked: { label: 'Revoked', tone: 'neutral' }
};

export const deviceStatus = (s: string) => DEVICE_STATUS[s] ?? { label: s, tone: 'neutral' };

export const CEILING: Record<string, string> = {
	inventory: 'Inventory only',
	scripts: 'Approved scripts',
	'scripts+adhoc': 'Scripts and ad-hoc'
};

export const ceilingLabel = (c: string | null | undefined) => (c ? (CEILING[c] ?? c) : 'Unknown');

export const OS: Record<string, string> = { windows: 'Windows', macos: 'macOS', linux: 'Linux' };

export const osLabel = (os: string) => OS[os] ?? os;

export const TASK_TONE: Record<string, Tone> = {
	succeeded: 'success',
	queued: 'neutral',
	delivered: 'neutral',
	accepted: 'neutral',
	running: 'warning',
	failed: 'danger',
	rejected: 'danger',
	timed_out: 'danger',
	expired: 'neutral'
};

/** e.g. 17179869184 → "16 GB". */
export function bytes(n: number | null | undefined): string {
	if (n === null || n === undefined) return '';
	const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
	let i = 0;
	let v = n;
	while (v >= 1024 && i < units.length - 1) {
		v /= 1024;
		i += 1;
	}
	return `${v >= 10 || i === 0 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

/** e.g. 93784 → "1 day 2 hours". */
export function duration(seconds: number | null | undefined): string {
	if (seconds === null || seconds === undefined) return '';
	const days = Math.floor(seconds / 86400);
	const hours = Math.floor((seconds % 86400) / 3600);
	const minutes = Math.floor((seconds % 3600) / 60);
	const part = (n: number, unit: string) => `${n} ${unit}${n === 1 ? '' : 's'}`;
	if (days) return hours ? `${part(days, 'day')} ${part(hours, 'hour')}` : part(days, 'day');
	if (hours) return part(hours, 'hour');
	return part(minutes, 'minute');
}

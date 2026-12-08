/** Formatting for run numbers: durations, rates, relative times. */

export type Range = '24h' | '7d' | '30d';
export const RANGES: { value: Range; label: string }[] = [
	{ value: '24h', label: 'Last 24h' },
	{ value: '7d', label: 'Last 7 days' },
	{ value: '30d', label: 'Last 30 days' }
];

export function parseRange(value: string | null): Range {
	return value === '24h' || value === '30d' ? value : '7d';
}

/** A duration in milliseconds, in the largest units that read well. */
export function duration(ms: number | null | undefined): string {
	if (ms === null || ms === undefined || !Number.isFinite(ms)) return '—';
	if (ms < 1000) return `${Math.round(ms)} ms`;
	const s = ms / 1000;
	if (s < 60) return `${s < 10 ? s.toFixed(1) : Math.round(s)} s`;
	const m = Math.floor(s / 60);
	if (m < 60) return `${m}m ${Math.round(s % 60)}s`;
	const h = Math.floor(m / 60);
	if (h < 48) return `${h}h ${m % 60}m`;
	return `${Math.floor(h / 24)}d ${h % 24}h`;
}

/** A 0–1 rate as a percentage. */
export function percent(rate: number | null | undefined): string {
	if (rate === null || rate === undefined) return '—';
	const p = rate * 100;
	return `${p >= 99.95 || p === 0 ? p.toFixed(0) : p.toFixed(1)}%`;
}

/** How long ago `at` was, from `now`. */
export function ago(at: string | Date, now: Date = new Date()): string {
	const ms = now.getTime() - new Date(at).getTime();
	const m = Math.round(ms / 60_000);
	if (m < 1) return 'just now';
	if (m < 60) return `${m}m ago`;
	const h = Math.round(m / 60);
	if (h < 48) return `${h}h ago`;
	return `${Math.round(h / 24)}d ago`;
}

/** A change between two counts, as "+12%" (null when there's nothing to compare). */
export function change(now: number, before: number): { text: string; up: boolean } | null {
	if (before === 0) return null;
	const pct = Math.round(((now - before) / before) * 100);
	if (pct === 0) return { text: 'same as before', up: false };
	return { text: `${pct > 0 ? '+' : ''}${pct}%`, up: pct > 0 };
}

/** The start of a chart slot, labelled for its length. */
export function slotLabel(at: string, slotSeconds: number): string {
	const d = new Date(at);
	if (slotSeconds >= 86_400)
		return d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
	return d.toLocaleString(undefined, {
		weekday: slotSeconds > 3600 ? 'short' : undefined,
		hour: 'numeric',
		minute: '2-digit'
	});
}

/** A run's time for a list: "Today 17:22", "Yesterday 13:32", "Thu 5 Nov 17:09". */
export function runTime(at: string, now: Date = new Date()): string {
	const d = new Date(at);
	const time = d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
	const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
	const days = Math.round((day(now) - day(d)) / 86_400_000);
	if (days === 0) return `Today ${time}`;
	if (days === 1) return `Yesterday ${time}`;
	return `${d.toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' })} ${time}`;
}

/** A run id, short enough for a list (its random tail). */
export function shortId(id: string): string {
	return id.replaceAll('-', '').slice(-6);
}

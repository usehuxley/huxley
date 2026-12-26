/** Settings → Backups' schedule: presets over a five-field cron. */

export type Frequency = 'daily' | 'weekly' | 'custom';

export interface Schedule {
	frequency: Frequency;
	/** `HH:MM`. */
	time: string;
	/** 0 (Sunday) to 6. */
	weekday: string;
	cron: string;
}

const pad = (n: number) => String(n).padStart(2, '0');

/** Reads a cron as a preset when it is one. */
export function scheduleOf(cron: string): Schedule {
	const parts = cron.trim().split(/\s+/);
	const [m, h, dom, mon, dow] = parts;
	const num = (v: string | undefined, max: number) =>
		v !== undefined && /^\d+$/.test(v) && Number(v) <= max ? Number(v) : null;
	const minute = num(m, 59);
	const hour = num(h, 23);
	if (parts.length === 5 && minute !== null && hour !== null && dom === '*' && mon === '*') {
		const time = `${pad(hour)}:${pad(minute)}`;
		if (dow === '*') return { frequency: 'daily', time, weekday: '0', cron };
		const day = num(dow, 7);
		if (day !== null) return { frequency: 'weekly', time, weekday: String(day % 7), cron };
	}
	return { frequency: 'custom', time: '02:00', weekday: '0', cron };
}

/** The cron for what the form says. */
export function cronOf(form: { frequency: string; time: string; weekday: string; cron: string }) {
	if (form.frequency === 'custom') return form.cron;
	const [h = '2', m = '0'] = form.time.split(':');
	const time = `${Number(m)} ${Number(h)}`;
	return form.frequency === 'weekly' ? `${time} * * ${Number(form.weekday) || 0}` : `${time} * * *`;
}

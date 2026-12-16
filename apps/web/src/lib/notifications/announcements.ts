import type { components } from '@usehuxley/api-client';
import type { BadgeTone } from '@usehuxley/ui';
import { formString } from '#lib/forms.ts';

type Audience = components['schemas']['Audience'];
type Severity = components['schemas']['AnnouncementSeverity'];
export type AnnouncementOption = components['schemas']['AnnouncementOption'];

export const SEVERITIES: { value: Severity; label: string }[] = [
	{ value: 'info', label: 'Info' },
	{ value: 'warning', label: 'Warning' },
	{ value: 'critical', label: 'Critical' }
];

export function severityTone(severity: Severity): BadgeTone {
	return severity === 'critical' ? 'danger' : severity === 'warning' ? 'warning' : 'info';
}

export function severityLabel(severity: Severity): string {
	return SEVERITIES.find((s) => s.value === severity)?.label ?? severity;
}

/** The audience chosen in the composer's form. */
export function audienceOf(form: FormData): Audience {
	const ids = (key: string) => form.getAll(key).map(String).filter(Boolean);
	const staff = {
		everyone: form.get('staffEveryone') === 'on',
		teams: ids('team'),
		roles: ids('role'),
		users: ids('user')
	};
	const clientMode = formString(form, 'clients') || 'none';
	const clients = {
		all: clientMode === 'all',
		orgs: clientMode === 'some' ? ids('org') : [],
		adminsOnly: form.get('adminsOnly') === 'on'
	};
	return {
		staff:
			staff.everyone || staff.teams.length || staff.roles.length || staff.users.length
				? staff
				: null,
		clients: clients.all || clients.orgs.length ? clients : null
	};
}

/** How many staff and client contacts, in words. */
export function reachText(staff: number, clients: number): string {
	const people = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;
	const parts = [];
	if (staff > 0) parts.push(people(staff, 'staff member', 'staff members'));
	if (clients > 0) parts.push(people(clients, 'client contact', 'client contacts'));
	return parts.length ? parts.join(' and ') : 'nobody';
}

/** Who an announcement was sent to, in words, using the composer's names. */
export function audienceText(
	audience: Audience | null | undefined,
	names: Map<string, string> = new Map()
): string {
	if (!audience) return '';
	const named = (ids: string[] | undefined) => (ids ?? []).map((id) => names.get(id) ?? 'someone');
	const parts: string[] = [];
	const s = audience.staff;
	if (s) {
		if (s.everyone) parts.push('all staff');
		if (s.teams?.length) parts.push(`teams: ${named(s.teams).join(', ')}`);
		if (s.roles?.length) parts.push(`roles: ${named(s.roles).join(', ')}`);
		if (s.users?.length) parts.push(`people: ${named(s.users).join(', ')}`);
	}
	const c = audience.clients;
	if (c) {
		const who = c.adminsOnly ? 'client admins' : 'client contacts';
		if (c.all) parts.push(`all ${who}`);
		else if (c.orgs?.length) parts.push(`${who} at ${named(c.orgs).join(', ')}`);
	}
	return parts.join('; ');
}

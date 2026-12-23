import { LEVELS, priorityOf } from './labels';

type Change = { from?: unknown; to?: unknown; changed?: boolean };

const FIELDS: Record<string, string> = {
	title: 'title',
	description: 'description',
	impact: 'impact',
	urgency: 'urgency',
	priority: 'priority',
	queue: 'queue',
	requester: 'requester',
	assignee: 'assignee',
	team: 'team',
	project: 'project'
};

/** A value from an activity entry as text. */
function text(value: unknown): string {
	return typeof value === 'string' || typeof value === 'number'
		? String(value)
		: JSON.stringify(value);
}

function shown(field: string, value: unknown): string {
	if (value === null || value === undefined || value === '') return 'none';
	if (field === 'impact' || field === 'urgency') {
		return LEVELS.find((l) => l.value === text(value))?.label.toLowerCase() ?? text(value);
	}
	if (field === 'priority') return priorityOf(text(value)).short;
	return text(value);
}

/**
 * One line describing an activity entry, e.g. "changed the status from New
 * to In Progress". `statusName` turns a status key into its name.
 */
export function describe(
	kind: string,
	details: Record<string, unknown>,
	statusName: (key: string) => string = (k) => k
): string {
	switch (kind) {
		case 'created':
			return 'created the ticket';
		case 'status':
			if (details.mergedInto) return `merged this ticket into ${text(details.mergedInto)}`;
			return `changed the status from ${statusName(text(details.from))} to ${statusName(text(details.to))}`;
		case 'sla': {
			const clock = details.clock === 'response' ? 'the first response' : 'resolution';
			return details.alert === 'warning'
				? `warned that ${clock} is nearly due`
				: `noted that ${clock} missed its SLA target`;
		}
		case 'link':
			return details.unlinked
				? `unlinked ${text(details.unlinked)}`
				: details.as === 'parent'
					? `made ${text(details.linked)} its parent`
					: details.as === 'child'
						? `added ${text(details.linked)} as a child`
						: details.as === 'problem'
							? `linked ${text(details.linked)} as its problem`
							: details.as === 'incident'
								? `linked ${text(details.linked)} as an incident it causes`
								: `linked ${text(details.linked)}`;
		case 'action':
			return `ran ${text(details.form)}`;
		case 'merge':
			return `merged ${text(details.merged)} into this ticket`;
		case 'escalated': {
			const to = details.from
				? `from ${text(details.from)} to ${text(details.to)}`
				: `to ${text(details.to)}`;
			return `escalated the ticket ${to}${details.reason ? `: ${text(details.reason)}` : ''}`;
		}
		case 'escalation_requested':
			return `asked to escalate the ticket to ${text(details.to)}: ${text(details.reason)}`;
		case 'escalation_declined':
			return `declined the escalation request: ${text(details.note)}`;
		case 'escalation_withdrawn':
			return 'withdrew the escalation request';
		case 'note':
			return details.kind === 'internal'
				? 'added an internal note'
				: details.kind === 'resolution'
					? 'added a resolution'
					: 'replied';
		default: {
			const parts = Object.entries(details as Record<string, Change>)
				.filter(([field]) => field in FIELDS)
				.map(([field, change]) => {
					if (change.changed) return `edited the ${FIELDS[field]}`;
					if (field === 'project') {
						return change.to === null || change.to === undefined
							? `removed it from project ${shown(field, change.from)}`
							: `related it to project ${shown(field, change.to)}`;
					}
					if (field === 'assignee' || field === 'team') {
						return change.to === null || change.to === undefined
							? `unassigned ${field === 'team' ? 'the team' : shown(field, change.from)}`
							: `assigned ${field === 'team' ? 'team ' : ''}${shown(field, change.to)}`;
					}
					return `changed the ${FIELDS[field]} from ${shown(field, change.from)} to ${shown(field, change.to)}`;
				});
			return parts.length > 0 ? parts.join(', ') : 'updated the ticket';
		}
	}
}

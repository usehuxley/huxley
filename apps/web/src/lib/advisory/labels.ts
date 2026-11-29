import type { BadgeTone } from '@usehuxley/ui';

export const ALIGNMENT_STATUSES = [
	{ value: 'aligned', label: 'Aligned' },
	{ value: 'misaligned', label: 'Misaligned' },
	{ value: 'not_applicable', label: 'Not applicable' },
	{ value: 'not_reviewed', label: 'Not reviewed' }
] as const;

export function alignmentTone(status: string): BadgeTone {
	return status === 'aligned' ? 'success' : status === 'misaligned' ? 'danger' : 'neutral';
}

export const PRIORITIES = [
	{ value: 'critical', label: 'Critical' },
	{ value: 'high', label: 'High' },
	{ value: 'medium', label: 'Medium' },
	{ value: 'low', label: 'Low' }
] as const;

export const STAKEHOLDER_ROLES = [
	{ value: 'decision_maker', label: 'Decision maker' },
	{ value: 'finance', label: 'Finance' },
	{ value: 'technical', label: 'Technical contact' },
	{ value: 'champion', label: 'Champion' },
	{ value: 'other', label: 'Other' }
] as const;

/** A score's tone: 80 and up good, under 60 poor. */
export function scoreTone(score: number | null | undefined): BadgeTone {
	if (score == null) return 'neutral';
	return score >= 80 ? 'success' : score >= 60 ? 'warning' : 'danger';
}

export function labelOf(list: readonly { value: string; label: string }[], value: string) {
	return list.find((x) => x.value === value)?.label ?? value;
}

export const REC_STATUSES = [
	{ value: 'draft', label: 'Draft' },
	{ value: 'proposed', label: 'Proposed' },
	{ value: 'approved', label: 'Approved' },
	{ value: 'deferred', label: 'Deferred' },
	{ value: 'declined', label: 'Declined' },
	{ value: 'done', label: 'Done' }
] as const;

export function recTone(status: string): BadgeTone {
	switch (status) {
		case 'approved':
		case 'done':
			return 'success';
		case 'proposed':
			return 'info';
		case 'declined':
			return 'danger';
		case 'deferred':
			return 'warning';
		default:
			return 'neutral';
	}
}

export const INITIATIVE_STATUSES = [
	{ value: 'proposed', label: 'Proposed' },
	{ value: 'approved', label: 'Approved' },
	{ value: 'in_progress', label: 'In progress' },
	{ value: 'done', label: 'Done' },
	{ value: 'deferred', label: 'Deferred' },
	{ value: 'declined', label: 'Declined' }
] as const;

export const EFFORTS = [
	{ value: '', label: 'Not set' },
	{ value: 'small', label: 'Small' },
	{ value: 'medium', label: 'Medium' },
	{ value: 'large', label: 'Large' }
] as const;

/** Money as the browser formats it, whole units. */
export function money(amount: string | number | null | undefined, currency = 'USD') {
	const n = Number(amount ?? 0);
	try {
		return new Intl.NumberFormat(undefined, {
			style: 'currency',
			currency,
			maximumFractionDigits: 0
		}).format(n);
	} catch {
		return `${currency} ${Math.round(n)}`;
	}
}

/** The quarters around today, for pickers. */
export function quarterOptions(from = new Date(), count = 12) {
	const out: { value: string; label: string }[] = [{ value: '', label: 'Not set' }];
	let y = from.getFullYear();
	let q = Math.floor(from.getMonth() / 3) + 1;
	for (let i = 0; i < count; i++) {
		out.push({ value: `${y}-Q${q}`, label: `Q${q} ${y}` });
		q += 1;
		if (q > 4) {
			q = 1;
			y += 1;
		}
	}
	return out;
}

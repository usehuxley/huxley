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

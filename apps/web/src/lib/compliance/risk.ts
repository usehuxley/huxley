import type { components } from '@usehuxley/api-client';

type Matrix = components['schemas']['RiskMatrix'];

export const TREATMENTS = [
	{ value: '', label: 'Not decided' },
	{ value: 'mitigate', label: 'Mitigate' },
	{ value: 'transfer', label: 'Transfer (insurance, a vendor)' },
	{ value: 'avoid', label: 'Avoid' },
	{ value: 'accept', label: 'Accept' }
] as const;

export const RISK_STATUSES = [
	{ value: 'identified', label: 'Identified' },
	{ value: 'treating', label: 'Being treated' },
	{ value: 'accepted', label: 'Accepted by the client' },
	{ value: 'closed', label: 'Closed' }
] as const;

/** The band a score falls in, on a matrix. */
export function band(matrix: Matrix | undefined, score: number) {
	return matrix?.bands.find((b) => score >= b.min && score <= b.max);
}

/** Tailwind classes for a heat map cell, by its band's tone. */
export function cellClass(tone: string | undefined) {
	switch (tone) {
		case 'success':
			return 'bg-success-soft text-fg';
		case 'warning':
			return 'bg-warning-soft text-fg';
		case 'danger':
			return 'bg-danger-soft text-fg';
		default:
			return 'bg-surface-sunken text-fg';
	}
}

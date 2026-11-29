import type { BadgeTone } from '@usehuxley/ui';

export const IMPL_STATUSES = [
	{ value: 'not_started', label: 'Not started' },
	{ value: 'planned', label: 'Planned' },
	{ value: 'partial', label: 'Partly in place' },
	{ value: 'implemented', label: 'Implemented' },
	{ value: 'not_applicable', label: 'Not applicable' }
] as const;

export const RESPONSIBILITIES = [
	{ value: 'msp', label: 'MSP' },
	{ value: 'client', label: 'Client' },
	{ value: 'shared', label: 'Shared' },
	{ value: 'third_party', label: 'Third party' }
] as const;

export const REQUIREMENT_STATUSES = [
	{ value: 'met', label: 'Met' },
	{ value: 'partial', label: 'Partly met' },
	{ value: 'not_met', label: 'Not met' },
	{ value: 'gap', label: 'Gap (no control)' },
	{ value: 'not_applicable', label: 'Not applicable' }
] as const;

export function label(list: readonly { value: string; label: string }[], value: string) {
	return list.find((x) => x.value === value)?.label ?? value;
}

export function requirementTone(status: string | null | undefined): BadgeTone {
	switch (status) {
		case 'met':
			return 'success';
		case 'partial':
			return 'warning';
		case 'not_met':
		case 'gap':
			return 'danger';
		default:
			return 'neutral';
	}
}

export function implTone(status: string): BadgeTone {
	switch (status) {
		case 'implemented':
			return 'success';
		case 'partial':
		case 'planned':
			return 'warning';
		case 'not_started':
			return 'danger';
		default:
			return 'neutral';
	}
}

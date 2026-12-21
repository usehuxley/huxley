import type { BadgeTone } from '@usehuxley/ui';

export const ENVELOPE_STATUSES = [
	{ value: 'draft', label: 'Draft' },
	{ value: 'sent', label: 'Out for Signature' },
	{ value: 'completed', label: 'Completed' },
	{ value: 'declined', label: 'Declined' },
	{ value: 'voided', label: 'Voided' },
	{ value: 'expired', label: 'Expired' }
] as const;

export function envelopeTone(status: string): BadgeTone {
	return status === 'completed'
		? 'success'
		: status === 'sent'
			? 'info'
			: status === 'declined' || status === 'voided'
				? 'danger'
				: status === 'expired'
					? 'warning'
					: 'neutral';
}

export const RECIPIENT_STATUSES = [
	{ value: 'waiting', label: 'Waiting' },
	{ value: 'sent', label: 'Sent' },
	{ value: 'viewed', label: 'Viewed' },
	{ value: 'signed', label: 'Signed' },
	{ value: 'declined', label: 'Declined' }
] as const;

export function recipientTone(status: string): BadgeTone {
	return status === 'signed'
		? 'success'
		: status === 'declined'
			? 'danger'
			: status === 'viewed'
				? 'accent'
				: status === 'sent'
					? 'info'
					: 'neutral';
}

export const FIELD_KINDS = [
	{ value: 'signature', label: 'Signature', width: 0.3, height: 0.06 },
	{ value: 'initials', label: 'Initials', width: 0.1, height: 0.05 },
	{ value: 'date', label: 'Date Signed', width: 0.2, height: 0.03 },
	{ value: 'name', label: 'Name', width: 0.25, height: 0.03 },
	{ value: 'text', label: 'Text', width: 0.25, height: 0.03 },
	{ value: 'checkbox', label: 'Checkbox', width: 0.03, height: 0.022 }
] as const;

export type FieldKind = (typeof FIELD_KINDS)[number]['value'];

/** Colours for signers, in order: each signer's fields share one. */
export const PARTY_COLOURS = ['#2563eb', '#d97706', '#059669', '#db2777', '#7c3aed', '#0891b2'];

export const SOURCES: Record<string, string> = {
	upload: 'Uploaded PDF',
	template: 'Template',
	quote: 'Quote',
	quote_acceptance: 'Quote Acceptance',
	agreement: 'Agreement',
	policy: 'Policy'
};

export const VERIFICATIONS: Record<string, string> = {
	email_link: 'Emailed link',
	email_code: 'Emailed code',
	huxley_sign_in: 'Signed in to Huxley',
	portal_sign_in: 'Signed in to the portal'
};

export function label(list: readonly { value: string; label: string }[], value: string): string {
	return list.find((s) => s.value === value)?.label ?? value;
}

export const when = (s: string | null | undefined) => (s ? new Date(s).toLocaleString() : '');
export const day = (s: string | null | undefined) => (s ? new Date(s).toLocaleDateString() : '');

export interface Party {
	/** A recipient id, or a template role key. */
	key: string;
	name: string;
}

export interface PlacedField {
	party: string;
	kind: FieldKind;
	page: number;
	x: number;
	y: number;
	width: number;
	height: number;
	required: boolean;
	label: string;
}

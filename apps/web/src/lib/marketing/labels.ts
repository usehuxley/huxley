import type { BadgeTone } from '@usehuxley/ui';

export { label, money } from '#lib/sales/labels.ts';

export const CAMPAIGN_KINDS = [
	{ value: 'email', label: 'Email' },
	{ value: 'event', label: 'Event' },
	{ value: 'webinar', label: 'Webinar' },
	{ value: 'advertising', label: 'Advertising' },
	{ value: 'content', label: 'Content' },
	{ value: 'other', label: 'Other' }
] as const;

export const CAMPAIGN_STATUSES = [
	{ value: 'planned', label: 'Planned' },
	{ value: 'active', label: 'Active' },
	{ value: 'completed', label: 'Completed' },
	{ value: 'cancelled', label: 'Cancelled' }
] as const;

export function campaignTone(status: string): BadgeTone {
	return status === 'active'
		? 'success'
		: status === 'planned'
			? 'info'
			: status === 'cancelled'
				? 'danger'
				: 'neutral';
}

export const MEMBER_STATUSES = [
	{ value: 'targeted', label: 'Targeted' },
	{ value: 'sent', label: 'Sent' },
	{ value: 'responded', label: 'Responded' },
	{ value: 'registered', label: 'Registered' },
	{ value: 'attended', label: 'Attended' },
	{ value: 'no_show', label: 'No show' },
	{ value: 'converted', label: 'Converted' },
	{ value: 'unsubscribed', label: 'Unsubscribed' },
	{ value: 'bounced', label: 'Bounced' }
] as const;

export function memberTone(status: string): BadgeTone {
	switch (status) {
		case 'responded':
		case 'registered':
			return 'info';
		case 'attended':
		case 'converted':
			return 'success';
		case 'unsubscribed':
		case 'bounced':
			return 'danger';
		case 'no_show':
			return 'warning';
		default:
			return 'neutral';
	}
}

export const CONSENT = [
	{ value: 'opted_in', label: 'Opted in' },
	{ value: 'opted_out', label: 'Opted out' }
] as const;

export const CONSENT_SOURCES = [
	{ value: 'manual', label: 'Recorded by staff' },
	{ value: 'import', label: 'Imported' },
	{ value: 'form', label: 'A form' },
	{ value: 'api', label: 'The API' },
	{ value: 'workflow', label: 'A workflow' },
	{ value: 'email_link', label: 'Their unsubscribe link' },
	{ value: 'one_click', label: 'Their mail app' }
] as const;

export const SUPPRESSIONS = [
	{ value: 'unsubscribed', label: 'Unsubscribed' },
	{ value: 'bounced', label: 'Bounced' },
	{ value: 'complaint', label: 'Marked as spam' },
	{ value: 'manual', label: 'Suppressed' }
] as const;

export const RELATIONSHIPS = [
	{ value: 'client', label: 'Client' },
	{ value: 'prospect', label: 'Prospect' },
	{ value: 'partner', label: 'Partner' },
	{ value: 'vendor', label: 'Vendor' }
] as const;

export const COMPANY_STATUSES = [
	{ value: 'active', label: 'Active' },
	{ value: 'inactive', label: 'Inactive' },
	{ value: 'onboarding', label: 'Onboarding' },
	{ value: 'offboarding', label: 'Offboarding' }
] as const;

/** `CMP-42`. */
export const campaignRef = (n: number) => `CMP-${n}`;

export const EMAIL_STATUSES = [
	{ value: 'draft', label: 'Draft' },
	{ value: 'scheduled', label: 'Scheduled' },
	{ value: 'sending', label: 'Sending' },
	{ value: 'sent', label: 'Sent' },
	{ value: 'cancelled', label: 'Cancelled' }
] as const;

export function emailTone(status: string): BadgeTone {
	return status === 'sent'
		? 'success'
		: status === 'sending' || status === 'scheduled'
			? 'info'
			: status === 'cancelled'
				? 'danger'
				: 'neutral';
}

export const SEND_STATUSES = [
	{ value: 'pending', label: 'Waiting' },
	{ value: 'sent', label: 'Sent' },
	{ value: 'failed', label: 'Failed' },
	{ value: 'skipped', label: 'Skipped' },
	{ value: 'bounced', label: 'Bounced' }
] as const;

export const SKIP_REASONS = [
	{ value: 'no_address', label: 'No email address' },
	{ value: 'suppressed', label: 'Address unsubscribed or bounced' },
	{ value: 'opted_out', label: 'Opted out' },
	{ value: 'not_opted_in', label: 'Hasn’t opted in' },
	{ value: 'cancelled', label: 'Email cancelled' }
] as const;

/** Merge fields an email can use. */
export const MERGE_FIELDS = [
	'{{contact.firstName}}',
	'{{contact.lastName}}',
	'{{contact.email}}',
	'{{company.name}}'
] as const;

import { formString } from '#lib/forms.ts';

type Kind = 'email' | 'event' | 'webinar' | 'advertising' | 'content' | 'other';
type Status = 'planned' | 'active' | 'completed' | 'cancelled';

/** A campaign's fields from a submitted form, for the API. */
export function campaignBody(form: FormData) {
	return {
		name: formString(form, 'name'),
		kind: (formString(form, 'kind') || 'email') as Kind,
		status: (formString(form, 'status') || 'planned') as Status,
		startsOn: formString(form, 'startsOn') || null,
		endsOn: formString(form, 'endsOn') || null,
		ownerId: formString(form, 'ownerId') || null,
		description: formString(form, 'description'),
		budget: formString(form, 'budget') || '0',
		actualCost: formString(form, 'actualCost') || '0',
		expectedRevenue: formString(form, 'expectedRevenue') || '0',
		currency: formString(form, 'currency') || 'USD'
	};
}

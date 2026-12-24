import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { components } from '@usehuxley/api-client';

type Kind = components['schemas']['SalesActivityKind'];
type Refs = { opportunityId?: string; leadId?: string; contactId?: string };

/** A `datetime-local` value (local time) as RFC 3339, or null. */
function instant(value: string): string | null {
	if (!value) return null;
	const d = new Date(value);
	return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

/**
 * The instant a form sent for `name`: the browser's own conversion
 * (`<name>Iso`, in the person's time zone) when there is one, else the
 * local value read here.
 */
function formInstant(form: FormData, name: string): string | null {
	const iso = formString(form, `${name}Iso`);
	return iso && !Number.isNaN(Date.parse(iso)) ? iso : instant(formString(form, name));
}

/** Form action: adds an activity to the record. */
export async function addActivity(event: RequestEvent, refs: Refs) {
	const form = await event.request.formData();
	const kind = (formString(form, 'kind') || 'note') as Kind;
	const duration = formString(form, 'durationMinutes').trim();
	const { data, error, response } = await api(event).POST('/api/v1/activities', {
		body: {
			kind,
			subject: formString(form, 'subject'),
			body: formString(form, 'body'),
			...refs,
			ownerId: formString(form, 'ownerId') || null,
			dueAt: kind === 'task' ? formInstant(form, 'when') : null,
			startsAt: kind === 'meeting' ? formInstant(form, 'when') : null,
			endsAt: kind === 'meeting' ? formInstant(form, 'ends') : null,
			durationMinutes: duration ? Number(duration) : null,
			outcome: formString(form, 'outcome') || null,
			location: kind === 'meeting' ? formString(form, 'location').trim() || null : null,
			done: kind === 'call' || (kind === 'meeting' && form.get('held') === 'on')
		}
	});
	if (!data) {
		return fail(response.status, { message: problemMessage(error, 'Could not add it.') });
	}
	return { message: 'Added.' };
}

/** Form action: marks an activity done, or not. */
export async function completeActivity(event: RequestEvent) {
	const form = await event.request.formData();
	const { data, error, response } = await api(event).POST('/api/v1/activities/{id}/done', {
		params: { path: { id: formString(form, 'activityId') } },
		body: { done: formString(form, 'done') === 'yes' }
	});
	if (!data) {
		return fail(response.status, { message: problemMessage(error, 'Could not change it.') });
	}
	return { message: data.doneAt ? 'Done.' : 'Opened again.' };
}

/**
 * Form action: changes a meeting's time, owner, place or subject (what
 * else it holds stays). Its calendar event follows (sc-255).
 */
export async function updateMeeting(event: RequestEvent) {
	const form = await event.request.formData();
	const id = formString(form, 'activityId');
	const client = api(event);
	const current = await client.GET('/api/v1/activities/{id}', { params: { path: { id } } });
	if (!current.data) {
		return fail(current.response.status, { message: 'That meeting is gone.' });
	}
	const a = current.data;
	const { data, error, response } = await client.PUT('/api/v1/activities/{id}', {
		params: { path: { id } },
		body: {
			kind: 'meeting',
			subject: formString(form, 'subject') || a.subject,
			body: a.body,
			ownerId: formString(form, 'ownerId') || a.ownerId || null,
			startsAt: formInstant(form, 'when'),
			endsAt: formInstant(form, 'ends'),
			durationMinutes: null,
			outcome: a.outcome ?? null,
			location: formString(form, 'location').trim() || null
		}
	});
	if (!data) {
		return fail(response.status, { message: problemMessage(error, 'Could not change it.') });
	}
	return { message: 'Meeting changed.' };
}

/** Form action: deletes an activity (a meeting comes off the calendar). */
export async function deleteActivity(event: RequestEvent) {
	const form = await event.request.formData();
	const { error, response } = await api(event).DELETE('/api/v1/activities/{id}', {
		params: { path: { id: formString(form, 'activityId') } }
	});
	if (!response.ok) {
		return fail(response.status, { message: problemMessage(error, 'Could not delete it.') });
	}
	return { message: 'Deleted.' };
}

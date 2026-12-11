import { fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { decisionsOf } from '#lib/assistant/live.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';

/*
 * The chat's form actions, for when it posts without JavaScript (with it,
 * answers stream through /assistant/stream). Shared by the Assistant page
 * and an engine project's Assistant tab.
 */

/** Starts a conversation, then opens it at `opened(id)`. */
export async function startConversation(event: RequestEvent, opened: (id: string) => string) {
	const form = await event.request.formData();
	const {
		data,
		error: problem,
		response
	} = await api(event).POST('/api/v1/assistant/conversations', {
		body: {
			orgId: formString(form, 'orgId'),
			text: formString(form, 'text'),
			...(formString(form, 'contextId')
				? {
						context: { kind: formString(form, 'contextKind'), id: formString(form, 'contextId') }
					}
				: {})
		}
	});
	if (!data) {
		return fail(response.status, {
			assistant: true,
			message: problemMessage(problem, 'The assistant could not answer.')
		});
	}
	redirect(303, opened(data.id));
}

/** Sends a message in a conversation. */
export async function sayInConversation(event: RequestEvent) {
	const form = await event.request.formData();
	const {
		data,
		error: problem,
		response
	} = await api(event).POST('/api/v1/assistant/conversations/{id}/messages', {
		params: { path: { id: formString(form, 'id') } },
		body: { text: formString(form, 'text') }
	});
	if (!data) {
		return fail(response.status, {
			assistant: true,
			message: problemMessage(problem, 'The assistant could not answer.')
		});
	}
	return { sent: true };
}

/** Approves or denies the actions a conversation is waiting on. */
export async function decideInConversation(event: RequestEvent) {
	const form = await event.request.formData();
	const {
		data,
		error: problem,
		response
	} = await api(event).POST('/api/v1/assistant/conversations/{id}/decisions', {
		params: { path: { id: formString(form, 'id') } },
		body: { decisions: decisionsOf(form) }
	});
	if (!data) {
		return fail(response.status, {
			assistant: true,
			message: problemMessage(problem, 'That did not work.')
		});
	}
	return { sent: true };
}

/** Deletes a conversation, then goes to `then`. */
export async function deleteConversation(event: RequestEvent, then: string) {
	const id = formString(await event.request.formData(), 'id');
	await api(event).DELETE('/api/v1/assistant/conversations/{id}', { params: { path: { id } } });
	redirect(303, then);
}

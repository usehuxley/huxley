import type { RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';

/** What story forms pick from: states, labels, epics, iterations, people and organizations. */
export async function devRefs(event: RequestEvent) {
	const client = api(event);
	const [states, labels, epics, iterations, people, orgs] = await Promise.all([
		client.GET('/api/v1/dev/states'),
		client.GET('/api/v1/dev/labels'),
		client.GET('/api/v1/dev/epics'),
		client.GET('/api/v1/dev/iterations'),
		client.GET('/api/v1/dev/people'),
		client.GET('/api/v1/orgs')
	]);
	return {
		states: states.data ?? [],
		labels: labels.data ?? [],
		epics: epics.data ?? [],
		iterations: iterations.data ?? [],
		people: people.data ?? [],
		orgs: (orgs.data ?? [])
			.filter((o) => o.status === 'active')
			.map((o) => ({ id: o.id, name: o.name, kind: o.kind }))
	};
}

/** A story's fields from the story form. */
export function storyOf(form: FormData) {
	const optional = (k: string) => formString(form, k) || null;
	const estimate = formString(form, 'estimate');
	return {
		storyType: (formString(form, 'storyType') || 'feature') as 'feature' | 'bug' | 'chore',
		title: formString(form, 'title'),
		description: formString(form, 'description'),
		stateId: optional('stateId'),
		epicId: optional('epicId'),
		iterationId: optional('iterationId'),
		ownerIds: form.getAll('ownerId').map(String),
		labelIds: form.getAll('labelId').map(String),
		requesterUserId: optional('requesterUserId'),
		estimate: estimate === '' ? null : Number(estimate),
		deadline: optional('deadline'),
		billable: form.has('billableShown') ? form.get('billable') === 'on' : null
	};
}

type Story = {
	storyType: 'feature' | 'bug' | 'chore';
	title: string;
	description: string;
	stateId: string;
	epicId?: string | null;
	iterationId?: string | null;
	ownerIds: string[];
	labelIds: string[];
	requesterUserId?: string | null;
	estimate?: number | null;
	deadline?: string | null;
	billable: boolean;
	archived: boolean;
	version: number;
};

/** A story as the input to replace it with (to change one thing). */
export function inputOf(story: Story) {
	return {
		storyType: story.storyType,
		title: story.title,
		description: story.description,
		stateId: story.stateId,
		epicId: story.epicId ?? null,
		iterationId: story.iterationId ?? null,
		ownerIds: story.ownerIds,
		labelIds: story.labelIds,
		requesterUserId: story.requesterUserId ?? null,
		estimate: story.estimate ?? null,
		deadline: story.deadline ?? null,
		billable: story.billable,
		archived: story.archived,
		version: story.version
	};
}

/** An epic's fields from the epic form. */
export function epicOf(form: FormData) {
	const optional = (k: string) => formString(form, k) || null;
	return {
		name: formString(form, 'name'),
		description: formString(form, 'description'),
		state: (formString(form, 'state') || 'todo') as 'todo' | 'in_progress' | 'done',
		ownerUserId: optional('ownerUserId'),
		deadline: optional('deadline')
	};
}

/** An iteration's fields from the iteration form. */
export function iterationOf(form: FormData) {
	return {
		name: formString(form, 'name'),
		description: formString(form, 'description') || null,
		startsOn: formString(form, 'startsOn'),
		endsOn: formString(form, 'endsOn')
	};
}

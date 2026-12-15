import { error, fail, redirect } from '@sveltejs/kit';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import { formString } from '#lib/forms.ts';
import { devRefs, inputOf, storyOf } from '#lib/dev/server.ts';
import { parseDuration } from '#lib/tickets/duration.ts';
import { fieldErrors } from '#lib/tickets/server.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const path = { params: { path: { id: event.params.id } } };
	const client = api(event);
	const [story, refs, comments, tasks, links, attachments, time, workTypes, git] =
		await Promise.all([
			client.GET('/api/v1/dev/stories/{id}', path),
			devRefs(event),
			client.GET('/api/v1/dev/stories/{id}/comments', path),
			client.GET('/api/v1/dev/stories/{id}/tasks', path),
			client.GET('/api/v1/dev/stories/{id}/links', path),
			client.GET('/api/v1/entities/{entity_type}/{id}/attachments', {
				params: { path: { entity_type: 'dev_story', id: event.params.id } }
			}),
			client.GET('/api/v1/dev/stories/{id}/time', path),
			client.GET('/api/v1/dev/work-types'),
			client.GET('/api/v1/dev/stories/{id}/git', path)
		]);
	if (story.response.status === 404) error(404, 'Story not found.');
	if (!story.data) error(story.response.status, 'Could not load the story.');
	const { user } = await event.parent();
	return {
		story: story.data,
		refs,
		comments: comments.data ?? [],
		tasks: tasks.data ?? [],
		links: links.data ?? [],
		attachments: attachments.data ?? [],
		time: time.data ?? [],
		workTypes: workTypes.data ?? [],
		git: git.data ?? [],
		userId: user.id,
		canWrite: user.grantedPermissions.includes('dev:write')
	};
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback) });

export const actions: Actions = {
	comment: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/stories/{id}/comments', {
			params: { path: { id: event.params.id } },
			body: {
				body: formString(form, 'body'),
				parentId: formString(form, 'parentId') || null,
				mentions: form.getAll('mentions').map(String)
			}
		});
		if (!data) return failed(response.status, problem, 'Could not add the comment.');
		return { commented: true };
	},
	deleteComment: async (event) => {
		const form = await event.request.formData();
		const { response, error: problem } = await api(event).DELETE(
			'/api/v1/dev/stories/{id}/comments/{comment_id}',
			{ params: { path: { id: event.params.id, comment_id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { deleted: true };
	},
	addTask: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/stories/{id}/tasks', {
			params: { path: { id: event.params.id } },
			body: { text: formString(form, 'text') }
		});
		if (!data) return failed(response.status, problem, 'Could not add the task.');
		return { task: true };
	},
	saveTask: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).PUT('/api/v1/dev/stories/{id}/tasks/{task_id}', {
			params: { path: { id: event.params.id, task_id: formString(form, 'id') } },
			body: { text: formString(form, 'text'), done: form.get('done') === 'true' }
		});
		if (!data) return failed(response.status, problem, 'Could not change the task.');
		return { task: true };
	},
	deleteTask: async (event) => {
		const form = await event.request.formData();
		const { response, error: problem } = await api(event).DELETE(
			'/api/v1/dev/stories/{id}/tasks/{task_id}',
			{ params: { path: { id: event.params.id, task_id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { task: true };
	},
	link: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/stories/{id}/links', {
			params: { path: { id: event.params.id } },
			body: {
				verb: formString(form, 'verb') as 'blocks' | 'relates_to' | 'duplicates',
				story: formString(form, 'story')
			}
		});
		if (!data) return failed(response.status, problem, 'Could not link it.');
		return { linked: true };
	},
	unlink: async (event) => {
		const form = await event.request.formData();
		const { response, error: problem } = await api(event).DELETE(
			'/api/v1/dev/stories/{id}/links/{link_id}',
			{ params: { path: { id: event.params.id, link_id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not unlink it.');
		return { linked: true };
	},
	logTime: async (event) => {
		const form = await event.request.formData();
		const minutes = parseDuration(formString(form, 'duration'));
		if (!minutes) return fail(400, { message: 'Say how long, e.g. 45m or 1h30m.' });
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/stories/{id}/time', {
			params: { path: { id: event.params.id } },
			body: {
				workTypeId: formString(form, 'workTypeId'),
				workedOn: formString(form, 'workedOn') || null,
				minutes,
				notes: formString(form, 'notes') || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not log the time.');
		return { logged: true };
	},
	deleteTime: async (event) => {
		const form = await event.request.formData();
		const { response, error: problem } = await api(event).DELETE(
			'/api/v1/dev/stories/{id}/time/{entry_id}',
			{ params: { path: { id: event.params.id, entry_id: formString(form, 'id') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not delete it.');
		return { deleted: true };
	},
	upload: async (event) => {
		const form = await event.request.formData();
		const file = form.get('file');
		if (!(file instanceof File) || file.size === 0) {
			return fail(400, { message: 'Choose a file to upload.' });
		}
		const body = new FormData();
		body.set('file', file, file.name);
		const response = await fetch(
			`${apiUrl}/api/v1/entities/dev_story/${encodeURIComponent(event.params.id)}/attachments`,
			{ method: 'POST', headers: apiHeaders(event), body }
		).catch(() => null);
		if (response?.status !== 201) {
			const problem: unknown = await response?.json().catch(() => undefined);
			return failed(response?.status ?? 503, problem, 'Could not upload the file.');
		}
		return { uploaded: true };
	},
	deleteAttachment: async (event) => {
		const form = await event.request.formData();
		const { response } = await api(event).DELETE('/api/v1/attachments/{id}', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (response.status !== 204) return fail(response.status, { message: 'Could not delete it.' });
		return { deleted: true };
	},
	save: async (event) => {
		const form = await event.request.formData();
		const version = Number(formString(form, 'version'));
		const {
			data,
			response,
			error: problem
		} = await api(event).PUT('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...storyOf(form), version }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the story.'),
				errors: fieldErrors(problem)
			});
		}
		return { saved: true };
	},
	move: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			response,
			error: problem
		} = await api(event).POST('/api/v1/dev/stories/{id}/move', {
			params: { path: { id: event.params.id } },
			body: { stateId: formString(form, 'stateId') }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not move it.') });
		}
		return { moved: true };
	},
	archive: async (event) => {
		const form = await event.request.formData();
		const { data: story } = await api(event).GET('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!story) error(404, 'Story not found.');
		const {
			data,
			response,
			error: problem
		} = await api(event).PUT('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } },
			body: { ...inputOf(story), archived: form.get('archived') === 'true' }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not change it.') });
		}
		return { archived: data.archived };
	},
	delete: async (event) => {
		const { response, error: problem } = await api(event).DELETE('/api/v1/dev/stories/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not delete it.') });
		}
		redirect(303, '/dev/stories');
	}
};

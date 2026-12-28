import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { deleteAction } from '#lib/server/archive.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { loadFolders } from '#lib/server/folders.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';
import type { LookupAction } from '#lib/form-renderer/builder.ts';
import type { Actions, PageServerLoad } from './$types';

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);

/**
 * The read-only (GET) integration actions the form's organization can
 * use, for the designer's lookup pickers; `null` when they can't be read
 * (the designer then takes an action by name).
 */
async function lookupActions(
	event: Parameters<PageServerLoad>[0],
	orgId: string
): Promise<LookupAction[] | null> {
	const { data } = await api(event).GET('/api/v1/integrations/actions', {
		params: { query: { orgId, schemas: true } }
	});
	if (!data) return null;
	return data
		.filter((a) => a.method.toUpperCase() === 'GET' && !a.deprecated)
		.map((a) => {
			const inputSchema: unknown = a.inputSchema;
			const props =
				isObj(inputSchema) && isObj(inputSchema.properties) ? inputSchema.properties : {};
			return {
				action: a.action,
				integration: a.integration,
				integrationName: a.integrationName,
				name: a.name,
				group: a.group ?? null,
				description: a.description ?? null,
				inputs: a.inputs.map((name) => {
					const schema = isObj(props[name]) ? props[name] : {};
					return {
						name,
						required: a.required.includes(name),
						...(typeof schema.type === 'string' ? { type: schema.type } : {}),
						...(typeof schema.description === 'string'
							? { description: schema.description.slice(0, 300) }
							: {})
					};
				})
			};
		});
}

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = { path: { id: event.params.id } };
	const [found, submissions, links, tagging, versions, folders, signupForms] = await Promise.all([
		client.GET('/api/v1/forms/{id}', { params }),
		client.GET('/api/v1/forms/{id}/submissions', { params }),
		client.GET('/api/v1/forms/{id}/links', { params }),
		loadItemTags(event, 'form', event.params.id),
		client.GET('/api/v1/forms/{id}/versions', { params }),
		loadFolders(event, 'form'),
		// Marketing sign-up forms a link may also sign people up on (none
		// without Marketing, or without access to it).
		client.GET('/api/v1/marketing/forms')
	]);
	if (found.response.status === 404) error(404, 'Form not found.');
	if (!found.data) error(503, 'Could not load the form.');
	return {
		form: found.data,
		lookupActions: await lookupActions(event, found.data.orgId),
		submissions: submissions.data ?? [],
		links: links.data ?? [],
		signupForms: (signupForms.data ?? [])
			.filter((f) => f.active)
			.map((f) => ({ value: f.id, label: f.name })),
		versions: versions.data ?? [],
		tagging,
		folders: folders.map((f) => ({ id: f.id, name: f.name, parentId: f.parentId ?? null })),
		origin: event.url.origin
	};
};

function parse(text: string): unknown {
	return text.trim() ? JSON.parse(text) : {};
}

export const actions: Actions = {
	delete: deleteAction('forms', '/forms'),
	tag: itemTagAction('form'),
	save: async (event) => {
		const form = await event.request.formData();
		let schema: unknown;
		let ui: unknown;
		try {
			schema = parse(formString(form, 'schema'));
			ui = parse(formString(form, 'ui'));
		} catch {
			return fail(400, { message: 'The schema and UI hints must be valid JSON.' });
		}
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/forms/{id}/draft', {
			params: { path: { id: event.params.id } },
			body: {
				revision: Number(formString(form, 'revision')),
				schema: schema as Record<string, unknown>,
				ui: ui as Record<string, unknown>
			}
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not save the draft.')
			});
		}
		return { message: 'Draft saved.' };
	},
	publish: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/forms/{id}/publish', {
			params: { path: { id: event.params.id } },
			body: { notes: formString(form, 'notes') || null }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not publish it.') });
		}
		return { message: `Published version ${data.currentVersion}.` };
	},
	details: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/forms/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				description: formString(form, 'description') || null,
				actionFor: formString(form, 'actionFor') || null,
				portal: form.get('portal') === 'on',
				portalCategory: formString(form, 'portalCategory') || null
			}
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Details saved.' };
	},
	archive: async (event) => {
		await api(event).POST('/api/v1/forms/{id}/archive', {
			params: { path: { id: event.params.id } }
		});
		return { message: 'Archived. It can no longer be submitted.' };
	},
	link: async (event) => {
		const form = await event.request.formData();
		const expires = formString(form, 'expiresAt');
		const signupFormId = formString(form, 'signupFormId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/forms/{id}/links', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				expiresAt: expires ? new Date(expires).toISOString() : null,
				signup: signupFormId
					? {
							formId: signupFormId,
							fields: {
								email: formString(form, 'signupEmail'),
								firstName: formString(form, 'signupFirstName') || undefined,
								lastName: formString(form, 'signupLastName') || undefined,
								company: formString(form, 'signupCompany') || undefined
							}
						}
					: null
			}
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not make the link.')
			});
		}
		return { linkToken: data.token };
	},
	revokeLink: async (event) => {
		const linkId = formString(await event.request.formData(), 'linkId');
		await api(event).POST('/api/v1/forms/{id}/links/{link_id}/revoke', {
			params: { path: { id: event.params.id, link_id: linkId } }
		});
		return { message: 'The link no longer works.' };
	},
	restore: async (event) => {
		await api(event).POST('/api/v1/forms/{id}/restore', {
			params: { path: { id: event.params.id } }
		});
		return { message: 'Restored.' };
	}
};

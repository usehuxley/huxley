import { error, fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { formString } from '#lib/forms.ts';
import { KINDS, kindInfo, type ProjectKind } from '#lib/projects/kinds.ts';
import { api } from '#lib/server/api.ts';
import {
	decideInConversation,
	deleteConversation,
	sayInConversation,
	startConversation
} from '#lib/server/assistant.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { itemTagAction, loadItemTags } from '#lib/server/tags.ts';
import type { Actions, PageServerLoad } from './$types';

/** An item of the project, or one that could join it, as the page lists it. */
export interface ProjectRow {
	id: string;
	key: string;
	name: string;
	updatedAt: string | null;
	archived: boolean;
	/** Versioned kinds: the published version and whether the draft differs. */
	version?: { current: number | null; draftChanged: boolean };
	/** The ids of its (shared) tags. */
	tagIds: string[];
}

interface Listed {
	id: string;
	key: string;
	name: string;
	orgId: string;
	projectId?: string | null;
	system?: boolean;
	updatedAt?: string;
	archived?: boolean;
	status?: string;
	currentVersion?: number | null;
	draftChanged?: boolean;
	/** A personal dashboard: it doesn't join projects. */
	ownerUserId?: string | null;
}

/** Every item of a kind the caller can see, through its list. */
async function listOf(event: RequestEvent, kind: ProjectKind): Promise<Listed[]> {
	const client = api(event);
	const response =
		kind === 'workflow'
			? await client.GET('/api/v1/workflows')
			: kind === 'form'
				? await client.GET('/api/v1/forms')
				: kind === 'script'
					? await client.GET('/api/v1/scripts')
					: kind === 'snippet'
						? await client.GET('/api/v1/snippets')
						: kind === 'report'
							? await client.GET('/api/v1/reports')
							: kind === 'report_block'
								? await client.GET('/api/v1/report-blocks')
								: kind === 'widget'
									? await client.GET('/api/v1/widgets')
									: kind === 'dashboard'
										? await dashboards(event)
										: await client.GET('/api/v1/datasets');
	return response.data ?? [];
}

/** The dashboards, as the other kinds' lists have their items. */
async function dashboards(event: RequestEvent): Promise<{ data?: Listed[] }> {
	const { data } = await api(event).GET('/api/v1/dashboards');
	return {
		data: data?.map((d) => ({
			...d,
			key: d.key ?? d.id,
			orgId: d.orgId ?? '',
			updatedAt: d.updatedAt ?? undefined
		}))
	};
}

const rowOf = (item: Listed, tagIds: string[] = []): ProjectRow => ({
	id: item.id,
	key: item.key,
	name: item.name,
	updatedAt: item.updatedAt ?? null,
	archived: item.archived ?? item.status === 'archived',
	version:
		item.draftChanged === undefined
			? undefined
			: { current: item.currentVersion ?? null, draftChanged: item.draftChanged },
	tagIds
});

/** Which tags each item of a kind carries (for the Tags filter). */
async function tagsOf(event: RequestEvent, kind: ProjectKind): Promise<Map<string, string[]>> {
	const { data } = await api(event).GET('/api/v1/folders/tags', { params: { query: { kind } } });
	const of = new Map<string, string[]>();
	for (const { itemId, tagId } of data ?? []) of.set(itemId, [...(of.get(itemId) ?? []), tagId]);
	return of;
}

export const load: PageServerLoad = async (event) => {
	const id = event.params.id;
	const client = api(event);
	const [project, items, pages, tagging] = await Promise.all([
		client.GET('/api/v1/engine-projects/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/engine-projects/{id}/items', { params: { path: { id } } }),
		client.GET('/api/v1/engine-projects/{id}/pages', { params: { path: { id } } }),
		loadItemTags(event, 'engine_project', id)
	]);
	if (project.response.status === 404) error(404, 'No such project.');
	if (!project.data || !items.data) error(503, 'Could not load the project.');
	const p = project.data;
	const members = items.data;
	// The kinds the caller can see here, with their items and what could join.
	const groups = await Promise.all(
		KINDS.filter((k) => members[k.plural] !== undefined).map(async (k) => {
			const [all, tagged] = await Promise.all([listOf(event, k.kind), tagsOf(event, k.kind)]);
			const inProject = new Set((members[k.plural] ?? []).map((i) => i.id));
			const listed = new Map(all.map((i) => [i.id, i]));
			return {
				kind: k.kind,
				rows: (members[k.plural] ?? []).map((i): ProjectRow => {
					const full = listed.get(i.id);
					const tagIds = tagged.get(i.id) ?? [];
					return full ? rowOf(full, tagIds) : { ...i, updatedAt: null, archived: false, tagIds };
				}),
				candidates: all
					.filter(
						(i) =>
							i.orgId === p.orgId &&
							!i.projectId &&
							!i.system &&
							!i.ownerUserId &&
							!inProject.has(i.id) &&
							!(i.archived ?? i.status === 'archived')
					)
					.map((i) => rowOf(i))
					.toSorted((a, b) => a.name.localeCompare(b.name))
			};
		})
	);
	return { project: p, groups, pages: pages.data ?? [], tagging };
};

async function setItems(event: RequestEvent, join: boolean) {
	const form = await event.request.formData();
	const kind = kindInfo(formString(form, 'kind'));
	const itemIds = form.getAll('itemId').filter((v): v is string => typeof v === 'string' && !!v);
	if (!kind) return fail(400, { message: 'Which kind of item?' });
	if (itemIds.length === 0) return fail(400, { message: `Choose ${kind.plural} first.` });
	const { error: problem, response } = await api(event).POST('/api/v1/engine-projects/items', {
		body: { kind: kind.kind, itemIds, projectId: join ? (event.params.id ?? '') : null }
	});
	if (!response.ok) {
		return fail(response.status, {
			message: problemMessage(
				problem,
				join ? `Could not add the ${kind.plural}.` : `Could not take the ${kind.one} out.`
			)
		});
	}
	const many = itemIds.length === 1 ? kind.one : `${itemIds.length} ${kind.plural}`;
	return {
		message: join ? `Added ${many} to the project.` : `Removed the ${kind.one} from the project.`
	};
}

async function patch(
	event: RequestEvent,
	body: { name?: string; description?: string; archived?: boolean },
	done: string
) {
	const { error: problem, response } = await api(event).PATCH('/api/v1/engine-projects/{id}', {
		params: { path: { id: event.params.id ?? '' } },
		body
	});
	if (!response.ok) {
		return fail(response.status, {
			message: problemMessage(problem, 'Could not change the project.')
		});
	}
	return { message: done };
}

/** What a knowledge page action that failed sends back. */
function pageFailure(status: number, problem: unknown, fallback: string) {
	return fail(status, { message: problemMessage(problem, fallback) });
}

const pagePath = (event: RequestEvent, slug: string) => ({
	params: { path: { id: event.params.id ?? '', slug } }
});

export const actions: Actions = {
	newPage: async (event) => {
		const form = await event.request.formData();
		const title = formString(form, 'title').trim();
		const slug = formString(form, 'slug').trim();
		if (!title || !slug) return fail(400, { message: 'Give the page a title and a slug.' });
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/engine-projects/{id}/pages', {
			params: { path: { id: event.params.id ?? '' } },
			body: { title, slug, body: '' }
		});
		if (!data) return pageFailure(response.status, problem, 'Could not make the page.');
		return { message: 'Page added.', pageSlug: data.slug };
	},
	savePage: async (event) => {
		const form = await event.request.formData();
		const slug = formString(form, 'slug');
		const body = formString(form, 'body');
		const revision = Number(formString(form, 'revision'));
		const {
			data,
			error: problem,
			response
		} = await api(event).PATCH('/api/v1/engine-projects/{id}/pages/{slug}', {
			...pagePath(event, slug),
			body: { revision, body }
		});
		if (data) return { message: 'Saved.', pageSlug: data.slug };
		if (response.status === 409 && isApiProblem(problem) && problem.currentRevision != null) {
			return fail(409, {
				conflict: true,
				currentRevision: problem.currentRevision,
				message: 'Someone else saved this page since you opened it.'
			});
		}
		return pageFailure(response.status, problem, 'Could not save the page.');
	},
	renamePage: async (event) => {
		const form = await event.request.formData();
		const slug = formString(form, 'slug');
		const title = formString(form, 'title').trim();
		const newSlug = formString(form, 'newSlug').trim();
		const revision = Number(formString(form, 'revision'));
		if (!title || !newSlug) return fail(400, { message: 'Give the page a title and a slug.' });
		const {
			data,
			error: problem,
			response
		} = await api(event).PATCH('/api/v1/engine-projects/{id}/pages/{slug}', {
			...pagePath(event, slug),
			body: { revision, title, slug: newSlug }
		});
		if (!data) return pageFailure(response.status, problem, 'Could not rename the page.');
		return { message: 'Page renamed.', pageSlug: data.slug, renamedFrom: slug };
	},
	deletePage: async (event) => {
		const form = await event.request.formData();
		const slug = formString(form, 'slug');
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/engine-projects/{id}/pages/{slug}',
			pagePath(event, slug)
		);
		if (!response.ok) return pageFailure(response.status, problem, 'Could not delete the page.');
		return { message: 'Page deleted.', deletedSlug: slug };
	},
	reorderPages: async (event) => {
		const form = await event.request.formData();
		const slugs = form.getAll('slug').filter((v): v is string => typeof v === 'string');
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/engine-projects/{id}/pages/order',
			{ params: { path: { id: event.params.id ?? '' } }, body: { slugs } }
		);
		if (!response.ok) {
			return pageFailure(response.status, problem, 'Could not reorder the pages.');
		}
		return { reordered: true };
	},
	// The Assistant tab, posting without JavaScript.
	assistantStart: (event) =>
		startConversation(
			event,
			(id) => `/engine/studio/${event.params.id}?tab=assistant&conversation=${id}`
		),
	assistantSay: sayInConversation,
	assistantDecide: decideInConversation,
	assistantDelete: (event) =>
		deleteConversation(event, `/engine/studio/${event.params.id}?tab=assistant`),
	tag: itemTagAction('engine_project'),
	add: (event) => setItems(event, true),
	remove: (event) => setItems(event, false),
	details: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		if (!name) return fail(400, { message: 'Give the project a name.' });
		return patch(event, { name, description: formString(form, 'description').trim() }, 'Saved.');
	},
	archive: (event) => patch(event, { archived: true }, 'Project archived.'),
	restore: (event) => patch(event, { archived: false }, 'Project restored.'),
	delete: async (event) => {
		const { error: problem, response } = await api(event).DELETE('/api/v1/engine-projects/{id}', {
			params: { path: { id: event.params.id } }
		});
		if (!response.ok) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not delete the project.')
			});
		}
		redirect(303, '/engine/studio');
	}
};

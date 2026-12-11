import { error, fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { KINDS, kindInfo, type ProjectKind } from '#lib/projects/kinds.ts';
import { api } from '#lib/server/api.ts';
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
						: await client.GET('/api/v1/datasets');
	return response.data ?? [];
}

const rowOf = (item: Listed): ProjectRow => ({
	id: item.id,
	key: item.key,
	name: item.name,
	updatedAt: item.updatedAt ?? null,
	archived: item.archived ?? item.status === 'archived',
	version:
		item.draftChanged === undefined
			? undefined
			: { current: item.currentVersion ?? null, draftChanged: item.draftChanged }
});

export const load: PageServerLoad = async (event) => {
	const id = event.params.id;
	const client = api(event);
	const [project, items, tagging] = await Promise.all([
		client.GET('/api/v1/engine-projects/{id}', { params: { path: { id } } }),
		client.GET('/api/v1/engine-projects/{id}/items', { params: { path: { id } } }),
		loadItemTags(event, 'engine_project', id)
	]);
	if (project.response.status === 404) error(404, 'No such project.');
	if (!project.data || !items.data) error(503, 'Could not load the project.');
	const p = project.data;
	const members = items.data;
	// The kinds the caller can see here, with their items and what could join.
	const groups = await Promise.all(
		KINDS.filter((k) => members[k.plural] !== undefined).map(async (k) => {
			const all = await listOf(event, k.kind);
			const inProject = new Set((members[k.plural] ?? []).map((i) => i.id));
			const listed = new Map(all.map((i) => [i.id, i]));
			return {
				kind: k.kind,
				rows: (members[k.plural] ?? []).map((i) => {
					const full = listed.get(i.id);
					return full ? rowOf(full) : { ...i, updatedAt: null, archived: false };
				}),
				candidates: all
					.filter(
						(i) =>
							i.orgId === p.orgId &&
							!i.projectId &&
							!i.system &&
							!inProject.has(i.id) &&
							!(i.archived ?? i.status === 'archived')
					)
					.map(rowOf)
					.toSorted((a, b) => a.name.localeCompare(b.name))
			};
		})
	);
	return { project: p, groups, tagging };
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

export const actions: Actions = {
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
		redirect(303, '/engine/projects');
	}
};

import { fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { cellsFor, fitPanels } from '#lib/home/panels.ts';
import { loadPanels } from '#lib/home/panels.server.ts';
import type { Actions, PageServerLoad } from './$types';

/**
 * Your day (sc-263): the greeting, and below it your Home dashboard, the one
 * you chose (where that's allowed, sc-284), or the one assigned to you, your
 * teams, your roles or your organization (else the built-in Home
 * dashboard), with your own numbers and your own work.
 */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const client = api(event);
	const { data: home } = await client.GET('/api/v1/home').catch(() => ({ data: undefined }));
	const placed = home ? cellsFor(home.cells, user) : [];
	const panels = await loadPanels(event, user, placed);
	// List panels shrink to what they hold, and what's below moves up.
	const cells = fitPanels(placed, panels);
	// What you can choose from: the dashboards you can see.
	const choices =
		home?.choice.allowed && user.grantedPermissions.includes('dashboard:read')
			? await client
					.GET('/api/v1/dashboards')
					.then((r) =>
						(r.data ?? []).map((d) => ({
							value: d.id,
							label: d.ownerUserId ? `${d.name} (yours)` : d.name
						}))
					)
					.catch(() => [])
			: [];
	return {
		home: home ? { ...home, cells } : null,
		panels,
		choices
	};
};

export const actions: Actions = {
	/** Your own Home dashboard, or (empty) back to the one assigned to you. */
	choose: async (event) => {
		const form = await event.request.formData();
		const dashboardId = formString(form, 'dashboardId') || null;
		const { data, error: problem } = await api(event).PUT('/api/v1/home/choice', {
			body: { dashboardId }
		});
		if (!data) {
			return fail(422, { choose: problemMessage(problem, 'Could not choose that dashboard.') });
		}
		return { message: dashboardId ? 'Home dashboard chosen.' : 'Back to your assigned one.' };
	}
};

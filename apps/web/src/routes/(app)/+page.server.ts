import { api } from '#lib/server/api.ts';
import { cellsFor } from '#lib/home/panels.ts';
import { loadPanels } from '#lib/home/panels.server.ts';
import type { PageServerLoad } from './$types';

/**
 * Your day (sc-263): the greeting, and below it your Home dashboard, the one
 * assigned to you, your teams, your roles or your organization (else the
 * built-in Home dashboard), with your own numbers and your own work.
 */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	const { data: home } = await api(event)
		.GET('/api/v1/home')
		.catch(() => ({ data: undefined }));
	const cells = home ? cellsFor(home.cells, user) : [];
	const panels = await loadPanels(event, user, cells);
	return {
		home: home ? { ...home, cells } : null,
		panels
	};
};

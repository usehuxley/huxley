import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import {
	requirementOptions,
	requirementsOf,
	saveRequirements
} from '#lib/workforce/requirements.server.ts';
import type { Actions, PageServerLoad } from './$types';

/** What each ticket type requires: needs the workforce and service desk modules. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('workforce')) error(404, 'Workforce is turned off.');
	if (!user.activeModules.includes('servicedesk')) error(404, 'The service desk is turned off.');
	if (!user.grantedPermissions.includes('workforce:manage'))
		error(403, 'You can’t set what ticket types require.');
	const [types, options] = await Promise.all([
		api(event).GET('/api/v1/servicedesk/types'),
		requirementOptions(event)
	]);
	if (!types.data) error(503, 'Could not load the ticket types.');
	const ticketTypes = types.data.map((t) => ({ id: t.id, name: t.name }));
	return {
		...options,
		ticketTypes,
		requirements: await requirementsOf(
			event,
			'ticket_type',
			ticketTypes.map((t) => t.id)
		)
	};
};

export const actions: Actions = {
	requirements: (event) => saveRequirements(event, 'ticket_type')
};

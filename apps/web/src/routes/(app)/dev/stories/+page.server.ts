import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import { devRefs } from '#lib/dev/server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const p = event.url.searchParams;
	const filter = {
		search: p.get('q') || undefined,
		stateId: p.get('state') || undefined,
		epicId: p.get('epic') || undefined,
		iterationId: p.get('iteration') || undefined,
		ownerId: p.get('owner') || undefined,
		labelId: p.get('label') || undefined,
		storyType: (p.get('type') || undefined) as 'feature' | 'bug' | 'chore' | undefined,
		archived: p.get('archived') === '1'
	};
	const [stories, refs] = await Promise.all([
		api(event).GET('/api/v1/dev/stories', { params: { query: filter } }),
		devRefs(event)
	]);
	if (!stories.data) error(stories.response.status, 'You can’t see development work.');
	const { user } = await event.parent();
	return {
		setup: await modulePacks(event, 'development'),
		stories: stories.data,
		refs,
		filter: { ...filter, q: filter.search ?? '' },
		canWrite: user.grantedPermissions.includes('dev:write')
	};
};

export const actions: Actions = { installModulePack };

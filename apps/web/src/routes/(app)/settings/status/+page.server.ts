import { error } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';
import { toPlatformStatus } from '#lib/status.ts';
import { isApiProblem } from '@usehuxley/api-client';
import type { PageServerLoad } from './$types';

/** Whether the API, and the database behind it, are up (`/readyz`). */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.grantedPermissions.includes('platform:modules:manage')) {
		error(403, 'You do not have access to the platform status.');
	}
	try {
		const { data, error: problem } = await api(event).GET('/readyz', {
			signal: AbortSignal.timeout(3000)
		});
		if (data) return { status: toPlatformStatus({ ok: true, version: data.version }) };
		return {
			status: toPlatformStatus({
				ok: false,
				detail: isApiProblem(problem) ? (problem.detail ?? undefined) : undefined
			})
		};
	} catch {
		return { status: toPlatformStatus(null) };
	}
};

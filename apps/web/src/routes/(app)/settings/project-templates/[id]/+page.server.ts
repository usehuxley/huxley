import { redirect } from '@sveltejs/kit';
import type { PageServerLoad } from './$types';

/** Moved to the Desk space. */
export const load: PageServerLoad = ({ params }) =>
	redirect(308, `/projects/templates/${encodeURIComponent(params.id)}`);

import { redirect } from '@sveltejs/kit';
import type { PageServerLoad } from './$types';

/** Moved to the Desk space. */
export const load: PageServerLoad = () => redirect(308, '/projects/templates');

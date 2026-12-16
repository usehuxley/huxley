import { loadCompanies } from '#lib/crm/company-page.server.ts';
import type { PageServerLoad } from './$types';

export const load: PageServerLoad = (event) => loadCompanies(event, 'provider');

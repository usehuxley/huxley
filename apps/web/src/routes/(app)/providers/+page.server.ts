import { createCompany, loadCompanies } from '#lib/crm/company-page.server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = (event) => loadCompanies(event, 'provider');

export const actions: Actions = {
	create: (event) => createCompany(event, 'provider')
};

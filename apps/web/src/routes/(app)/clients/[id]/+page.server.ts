import { companyActions, loadCompany } from '#lib/crm/company-page.server.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = (event) => loadCompany(event, 'client');
export const actions = companyActions satisfies Actions;

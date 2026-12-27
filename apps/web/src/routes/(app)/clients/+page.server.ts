import { createCompany, loadCompanies } from '#lib/crm/company-page.server.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const [companies, setup] = await Promise.all([
		loadCompanies(event, 'client'),
		// Client health scores and decline notices come from a required pack
		// (sc-363); none while client experience is off.
		modulePacks(event, 'cx')
	]);
	return { ...companies, setup };
};

export const actions: Actions = {
	create: (event) => createCompany(event, 'client'),
	installModulePack
};

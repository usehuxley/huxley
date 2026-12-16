import {
	loadReportItem,
	reportDefaultActions,
	reportItemActions,
	scheduleReport
} from '#lib/server/reports.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => loadReportItem(event, 'reports');

export const actions: Actions = {
	...reportItemActions('reports', '/reports'),
	...reportDefaultActions,
	schedule: scheduleReport
};

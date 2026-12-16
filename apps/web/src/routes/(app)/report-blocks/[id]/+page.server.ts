import { loadReportItem, reportItemActions } from '#lib/server/reports.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => loadReportItem(event, 'report-blocks');

export const actions: Actions = reportItemActions('report-blocks', '/report-blocks');

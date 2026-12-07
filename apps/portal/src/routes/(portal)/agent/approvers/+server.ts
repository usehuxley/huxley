import { json, type RequestHandler } from '@sveltejs/kit';
import { api } from '#lib/server/api.ts';

/** Starts enrolling the visitor as one of the company's approvers. */
export const POST: RequestHandler = async (event) => {
	const { data, error, response } = await api(event).POST('/api/portal/v1/agents/approvers/enrol');
	if (!data) {
		const detail = (error as { detail?: string } | undefined)?.detail;
		return json({ message: detail ?? 'Could not start.' }, { status: response.status });
	}
	return json(data, { headers: { 'cache-control': 'no-store' } });
};

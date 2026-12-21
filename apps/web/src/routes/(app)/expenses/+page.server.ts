import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { applyReading, deleteExpense, logExpense, uploadReceipt } from '#lib/expenses/server.ts';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const params = event.url.searchParams;
	const status = (['draft', 'submitted', 'approved', 'rejected', 'reimbursed'] as const).find(
		(s) => s === params.get('status')
	);
	const { user } = await event.parent();
	const q = params.get('q')?.trim() ?? '';
	const everyone =
		params.get('who') === 'everyone' && user.grantedPermissions.includes('expense:read');
	const [entries, categories, orgs] = await Promise.all([
		client.GET('/api/v1/expenses', {
			params: { query: { status, q: q || undefined, userId: everyone ? undefined : user.id } }
		}),
		client.GET('/api/v1/expense-categories'),
		client.GET('/api/v1/orgs')
	]);
	if (entries.response.status === 404) error(404, 'Expenses are turned off.');
	if (!entries.data) error(entries.response.status === 403 ? 403 : 503, 'Could not load expenses.');
	const all = orgs.data ?? [];
	return {
		entries: entries.data,
		categories: (categories.data ?? []).filter((c) => c.active),
		targets: [
			...all
				.filter((o) => o.kind === 'provider')
				.map((o) => ({ value: o.id, label: `${o.name} (internal)` })),
			...all
				.filter((o) => o.kind === 'client')
				.sort((a, b) => a.name.localeCompare(b.name))
				.map((o) => ({ value: o.id, label: o.name }))
		],
		status: status ?? '',
		q,
		everyone,
		canReadAll: user.grantedPermissions.includes('expense:read'),
		canWrite: user.grantedPermissions.includes('expense:write'),
		canConfigure: user.grantedPermissions.includes('expense:configure'),
		me: user.id,
		setup: await modulePacks(event, 'expenses')
	};
};

export const actions: Actions = {
	installModulePack,
	logExpense: (event) => logExpense(event, 'org', null),
	uploadReceipt: (event) => uploadReceipt(event),
	applyReading: (event) => applyReading(event),
	deleteExpense: (event) => deleteExpense(event),
	submitReport: async (event) => {
		const form = await event.request.formData();
		const entryIds = form.getAll('entryIds').map(String);
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/expense-reports', {
			body: { title: formString(form, 'title') || null, entryIds }
		});
		if (!data)
			return fail(response.status, { message: problemMessage(problem, 'Could not submit them.') });
		redirect(303, `/expenses/reports/${data.id}`);
	}
};

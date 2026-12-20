import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

/** Expense categories, kept by those with expense:configure. */
export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	if (!user.activeModules.includes('expenses')) error(404, 'Expenses are turned off.');
	if (!user.grantedPermissions.includes('expense:configure'))
		error(403, 'You can’t keep the expense categories.');
	const { data, response } = await api(event).GET('/api/v1/expense-categories');
	if (response.status === 404) error(404, 'Expenses are turned off.');
	if (!data) error(503, 'Could not load the expense categories.');
	return { categories: data };
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback) });

export const actions: Actions = {
	saveCategory: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'id');
		const kind: 'mileage' | 'expense' =
			formString(form, 'kind') === 'mileage' ? 'mileage' : 'expense';
		const body = {
			name: formString(form, 'name'),
			kind,
			billable: form.get('billable') === 'on',
			reimbursable: form.get('reimbursable') === 'on',
			markupPct: formString(form, 'markupPct').trim() || null,
			limitAmount: formString(form, 'limitAmount').trim() || null,
			receiptRequired: form.get('receiptRequired') === 'on',
			active: form.get('active') === 'on'
		};
		const client = api(event);
		const { data, error, response } = id
			? await client.PUT('/api/v1/expense-categories/{id}', { params: { path: { id } }, body })
			: await client.POST('/api/v1/expense-categories', { body });
		if (!data) return failed(response.status, error, 'Could not save the category.');
		return { message: 'Saved.' };
	}
};

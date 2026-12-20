import { fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { defaultCurrency } from '#lib/server/currency.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [rates, currency] = await Promise.all([
		client.GET('/api/v1/mileage-rates'),
		defaultCurrency(event)
	]);
	return { rates: rates.data ?? [], defaultCurrency: currency };
};

const failed = (status: number, problem: unknown, fallback: string) =>
	fail(status, { message: problemMessage(problem, fallback) });

export const actions: Actions = {
	setRate: async (event) => {
		const form = await event.request.formData();
		const { data, error, response } = await api(event).PUT('/api/v1/mileage-rates', {
			body: {
				unit: formString(form, 'unit') || 'mi',
				rate: formString(form, 'rate'),
				currency: formString(form, 'currency') || 'USD',
				effectiveFrom: formString(form, 'effectiveFrom')
			}
		});
		if (!data) return failed(response.status, error, 'Could not set the rate.');
		return { message: 'Rate set.' };
	},
	deleteRate: async (event) => {
		const form = await event.request.formData();
		const { response, error } = await api(event).DELETE('/api/v1/mileage-rates/{id}', {
			params: { path: { id: formString(form, 'id') } }
		});
		if (!response.ok) return failed(response.status, error, 'Could not remove it.');
		return { message: 'Removed.' };
	}
};

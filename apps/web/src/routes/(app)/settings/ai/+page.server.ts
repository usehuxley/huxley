import { error, fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { parseChoice, type AiUse } from '#lib/ai/choice.ts';
import type { Actions, PageServerLoad } from './$types';

const useOf = (form: FormData): AiUse =>
	formString(form, 'use') === 'embeddings' ? 'embeddings' : 'chat';
const noun = (use: AiUse) => (use === 'chat' ? 'Chat model' : 'Embeddings model');

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const orgs = (await client.GET('/api/v1/orgs')).data ?? [];
	const orgId = event.url.searchParams.get('org') ?? orgs[0]?.id;
	if (!orgId) error(404, 'No organization to set up.');
	const [settings, chat, embeddings, budgets, calls] = await Promise.all([
		client.GET('/api/v1/ai/settings', { params: { query: { orgId } } }),
		client.GET('/api/v1/integrations/ai/providers', { params: { query: { orgId, use: 'chat' } } }),
		client.GET('/api/v1/integrations/ai/providers', {
			params: { query: { orgId, use: 'embeddings' } }
		}),
		client.GET('/api/v1/ai/budgets', { params: { query: { orgId } } }),
		client.GET('/api/v1/ai/calls', { params: { query: { orgId } } })
	]);
	if (settings.response.status === 403 || settings.response.status === 404) {
		error(403, 'You do not have access to AI settings here.');
	}
	if (!settings.data) error(503, 'Could not load the AI settings.');
	return {
		orgId,
		orgs: orgs.map((o) => ({ id: o.id, name: o.name })),
		settings: settings.data,
		providers: { chat: chat.data ?? [], embeddings: embeddings.data ?? [] },
		budgets: budgets.data ?? [],
		calls: calls.data ?? []
	};
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const use = useOf(form);
		const choice = parseChoice(formString(form, 'choice'));
		if (!choice) return fail(400, { message: 'Choose an AI provider.', use });
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/ai/settings', {
			body: { orgId: formString(form, 'orgId'), use, choice }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: `${noun(use)} saved.` };
	},
	remove: async (event) => {
		const form = await event.request.formData();
		const use = useOf(form);
		const { response, error: problem } = await api(event).DELETE('/api/v1/ai/settings', {
			params: { query: { orgId: formString(form, 'orgId'), use } }
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not remove it.') });
		}
		return { message: `${noun(use)} removed: the one above is used.` };
	},
	test: async (event) => {
		const form = await event.request.formData();
		const use = useOf(form);
		const choice = parseChoice(formString(form, 'choice'));
		if (!choice) return fail(400, { message: 'Nothing to test.' });
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/ai/test', {
			body: { orgId: formString(form, 'orgId'), use, choice }
		});
		if (!data) {
			return fail(response.status, { message: problemMessage(problem, 'The test failed.') });
		}
		return { test: data, use };
	},
	workflowDefault: async (event) => {
		const form = await event.request.formData();
		const orgId = formString(form, 'orgId');
		const choice = parseChoice(formString(form, 'choice'));
		if (!choice) return fail(400, { message: 'Choose an AI provider.' });
		const { error: problem, response } = await api(event).PUT('/api/v1/orgs/{id}/variables/{key}', {
			params: { path: { id: orgId, key: 'ai_model' } },
			body: {
				type: 'ai_model',
				value: choice,
				locked: false,
				description: "The AI provider and model AI steps use when they don't name one"
			}
		});
		if (response.status !== 204) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: 'Workflow default saved.' };
	},
	budget: async (event) => {
		const periodOf = (v: string) => (v === 'day' || v === 'week' ? v : 'month');
		const form = await event.request.formData();
		const raw = formString(form, 'budget').trim();
		const levels = formString(form, 'alertPercents')
			.split(/[\s,%]+/)
			.filter(Boolean)
			.map(Number);
		if (levels.some((n) => !Number.isInteger(n))) {
			return fail(400, { message: 'Alert levels are whole percentages, such as 50, 80, 100.' });
		}
		const { error: problem, response } = await api(event).PUT('/api/v1/ai/budgets', {
			body: {
				connectionId: formString(form, 'connectionId'),
				tokenBudget: raw ? Number(raw) : null,
				period: periodOf(formString(form, 'period')),
				alertPercents: levels,
				alertExceeded: form.has('alertExceeded'),
				stopAtBudget: form.has('stopAtBudget')
			}
		});
		if (!response.ok) {
			return fail(response.status, { message: problemMessage(problem, 'Could not save it.') });
		}
		return { message: raw ? 'Budget saved.' : 'Budget removed.' };
	}
};

import { expect, type APIRequestContext } from '@playwright/test';

/**
 * Pack workflows arrive published with their triggers (but `manual`) off:
 * switches them all on in the draft and publishes it, as an admin would.
 */
export async function switchOnTriggers(api: APIRequestContext, id: string) {
	const found = await api.get(`/api/v1/workflows/${id}`);
	expect(found.status(), await found.text()).toBe(200);
	const workflow = (await found.json()) as {
		revision: number;
		draft: { spec?: { triggers?: Record<string, unknown>[] } };
	};
	for (const trigger of workflow.draft.spec?.triggers ?? []) delete trigger.disabled;
	const saved = await api.put(`/api/v1/workflows/${id}/draft`, {
		data: { revision: workflow.revision, document: workflow.draft }
	});
	expect(saved.status(), await saved.text()).toBe(200);
	const published = await api.post(`/api/v1/workflows/${id}/publish`, { data: {} });
	expect(published.status(), await published.text()).toBe(200);
}

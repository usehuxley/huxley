import { expect, type APIRequestContext, type Page } from '@playwright/test';

/**
 * On a workflow's page: opens Run, fills the inputs (JSON), and starts a test
 * run of the saved draft, or a published version.
 */
export async function startRun(page: Page, options: { inputs?: string; version?: number } = {}) {
	await page.getByRole('button', { name: 'Run', exact: true }).click();
	const dialog = page.getByRole('dialog', { name: /^Run / });
	if (options.inputs !== undefined) {
		await dialog.getByRole('textbox', { name: 'Inputs' }).fill(options.inputs);
	}
	await dialog
		.getByRole('button', {
			name: options.version ? `Run version ${options.version}` : 'Test run the draft'
		})
		.click();
}

/** On a workflow's page: opens Publish and publishes the saved draft as `version`. */
export async function publishVersion(page: Page, version: number, notes?: string) {
	await page.getByRole('button', { name: `Publish v${version}`, exact: true }).click();
	const dialog = page.getByRole('dialog', { name: `Publish version ${version}` });
	if (notes) await dialog.getByLabel('Release notes').fill(notes);
	await dialog.getByRole('button', { name: `Publish version ${version}` }).click();
	await expect(dialog).toHaveCount(0);
}

/** On a workflow's page: opens an entry of the More menu (e.g. "Runs as…"). */
export async function openMore(page: Page, item: string) {
	await page.getByRole('button', { name: 'More', exact: true }).click();
	await page.getByRole('button', { name: item }).click();
}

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

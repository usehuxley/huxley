import { page } from 'vitest/browser';
import { describe, expect, it } from 'vitest';
import { render } from 'vitest-browser-svelte';
import type { ActionChoice, EditorContext } from './context.ts';
import StepPanel from './StepPanel.svelte';

const choice = (
	integration: string,
	key: string,
	name: string,
	required: string[] = []
): ActionChoice => ({
	action: `${integration}/${key}`,
	integration,
	integrationName: integration.toUpperCase(),
	name,
	method: 'GET',
	path: `/${key}`,
	inputs: required,
	required,
	deprecated: false
});

const ACTIONS: ActionChoice[] = [
	...Array.from({ length: 9 }, (_, n) => choice('rmm', `things${n}`, `List things ${n}`)),
	choice('rmm', 'reboot', 'Reboot a device', ['id']),
	choice('psa', 'tickets', 'List tickets')
];

function editorWith(step: Record<string, unknown>) {
	const editor: EditorContext = $state({
		document: { apiVersion: 'usehuxley.io/v1', kind: 'Workflow', spec: { steps: [step] } },
		selected: ['spec', 'steps', 0],
		readonly: false,
		select() {},
		changed() {},
		problems: () => [],
		problemsWithin: () => [],
		actions: ACTIONS
	});
	return editor;
}

const stepOf = (editor: EditorContext) =>
	((editor.document.spec as Record<string, unknown>).steps as Record<string, unknown>[])[0];

describe('integration action picker', () => {
	it('picks the integration, then one of its actions', async () => {
		const editor = editorWith({ id: 'call', type: 'integration.action', action: '', with: {} });
		await render(StepPanel, { editor });
		const integration = page.getByLabelText('Integration', { exact: true });
		const action = page.getByLabelText('Action', { exact: true });
		await expect.element(action).toBeDisabled();

		await integration.selectOptions('rmm');
		await expect.element(action).toBeEnabled();
		await page.getByRole('searchbox', { name: 'Search actions' }).fill('reboot');
		await expect
			.element(page.getByRole('option', { name: 'List things 1' }))
			.not.toBeInTheDocument();
		await action.selectOptions('rmm/reboot');
		expect(stepOf(editor).action).toBe('rmm/reboot');
		expect(stepOf(editor).with).toEqual({ id: '' });

		// Another integration clears the action and its blank inputs.
		await integration.selectOptions('psa');
		await expect.poll(() => stepOf(editor).action).toBeUndefined();
		expect(stepOf(editor).with).toEqual({});
		await expect
			.element(page.getByRole('searchbox', { name: 'Search actions' }))
			.not.toBeInTheDocument();
		await action.selectOptions('psa/tickets');
		expect(stepOf(editor).action).toBe('psa/tickets');
	});

	it('shows a saved action under its integration, and one not imported as it is', async () => {
		const saved = editorWith({ id: 'call', type: 'integration.action', action: 'psa/tickets' });
		const { unmount } = await render(StepPanel, { editor: saved });
		await expect.element(page.getByLabelText('Integration', { exact: true })).toHaveValue('psa');
		await expect.element(page.getByLabelText('Action', { exact: true })).toHaveValue('psa/tickets');
		await unmount();

		const unknown = editorWith({ id: 'call', type: 'integration.action', action: 'gone/old' });
		await render(StepPanel, { editor: unknown });
		await expect.element(page.getByLabelText('Integration', { exact: true })).toHaveValue('gone');
		await expect.element(page.getByLabelText('Action', { exact: true })).toHaveValue('gone/old');
	});
});

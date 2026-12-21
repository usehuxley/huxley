import { page } from 'vitest/browser';
import { describe, expect, it } from 'vitest';
import { render } from 'vitest-browser-svelte';
import type { EditorContext } from './context.ts';
import TriggerPanel from './TriggerPanel.svelte';

function editorWith(spec: Record<string, unknown>, problems: Record<string, string[]> = {}) {
	const editor: EditorContext & { changes: number } = $state({
		document: { apiVersion: 'usehuxley.io/v1', kind: 'Workflow', spec },
		selected: ['spec', 'triggers'],
		readonly: false,
		changes: 0,
		select() {},
		changed() {
			editor.changes++;
		},
		problems: () => [],
		problemsWithin: (prefix: string) => problems[prefix] ?? [],
		actions: []
	});
	return editor;
}

const inputs = (editor: EditorContext) =>
	(editor.document.spec as Record<string, unknown>).inputs as Record<string, unknown>;

describe('Start panel inputs', () => {
	it('adds, fills in and removes an input', async () => {
		const editor = editorWith({ steps: [] });
		await render(TriggerPanel, { editor });
		await expect.element(page.getByText('No inputs.')).toBeInTheDocument();

		await page.getByRole('button', { name: 'Add Input' }).click();
		expect(inputs(editor)).toEqual({ type: 'object', properties: { input_1: { type: 'string' } } });

		await page.getByLabelText('Name', { exact: true }).fill('email');
		await page.getByLabelText('Label').fill('Email address');
		await page.getByLabelText('Required').click();
		await page.getByLabelText('Default').fill('ada@example.com');
		await page.getByLabelText('Allowed values').fill('ada@example.com, bob@example.com');
		await page.getByLabelText('Description').fill('Who to invite');
		await page.getByLabelText('Label').click(); // commits the last change

		await expect
			.poll(() => inputs(editor))
			.toEqual({
				type: 'object',
				required: ['email'],
				properties: {
					email: {
						type: 'string',
						title: 'Email address',
						default: 'ada@example.com',
						enum: ['ada@example.com', 'bob@example.com'],
						description: 'Who to invite'
					}
				}
			});
		expect(editor.changes).toBeGreaterThan(0);

		await page.getByRole('button', { name: 'Remove Input' }).click();
		expect((editor.document.spec as Record<string, unknown>).inputs).toBeUndefined();
	});

	it('types defaults and keeps what it does not edit', async () => {
		const editor = editorWith({
			steps: [],
			inputs: {
				type: 'object',
				properties: {
					days: { type: 'integer', minimum: 0, default: 3 },
					note: { type: 'string' }
				}
			}
		});
		await render(TriggerPanel, { editor });
		await page.getByText('days', { exact: true }).click();

		const fieldDefault = page.getByLabelText('Default').first();
		await expect.element(fieldDefault).toHaveValue('3');
		await fieldDefault.fill('2.5');
		await page.getByLabelText('Description').first().click();
		await expect.element(page.getByText('Not a whole number')).toBeInTheDocument();
		await fieldDefault.fill('7');
		await page.getByLabelText('Description').first().click();
		await expect
			.poll(() => (inputs(editor).properties as Record<string, unknown>).days)
			.toEqual({ type: 'integer', minimum: 0, default: 7 });

		// A name another input has is refused.
		await page.getByLabelText('Name', { exact: true }).first().fill('note');
		await page.getByLabelText('Description').first().click();
		await expect.element(page.getByText('Another input has this name')).toBeInTheDocument();

		// Yes or no drops a default that no longer fits.
		await page.getByLabelText('Type').first().selectOptions('boolean');
		await expect
			.poll(() => (inputs(editor).properties as Record<string, unknown>).days)
			.toEqual({ type: 'boolean', minimum: 0 });
	});

	it('leaves inputs it cannot show to Code, and shows their problems', async () => {
		const editor = editorWith(
			{ steps: [], inputs: { $ref: '#/somewhere' } },
			{ 'spec.inputs': ['inputs must be a JSON Schema of type object'] }
		);
		await render(TriggerPanel, { editor });
		await expect.element(page.getByText(/Edit them in Code/)).toBeInTheDocument();
		await expect
			.element(page.getByText('inputs must be a JSON Schema of type object'))
			.toBeInTheDocument();
		await expect.element(page.getByRole('button', { name: 'Add Input' })).not.toBeInTheDocument();
	});
});

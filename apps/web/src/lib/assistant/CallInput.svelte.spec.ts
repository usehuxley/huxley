import { page } from 'vitest/browser';
import { describe, expect, it } from 'vitest';
import { render } from 'vitest-browser-svelte';
import CallInput from './CallInput.svelte';

const schema = {
	type: 'object',
	required: ['email'],
	properties: {
		email: { type: 'string', format: 'email', title: 'Email' },
		kind: { type: 'string', enum: ['New', 'Other'], title: 'Kind' }
	}
};

describe('CallInput', () => {
	it('previews a form call, disabled, with its JSON a toggle away', async () => {
		await render(CallInput, {
			call: { id: 'c1', name: 'create_form_draft', input: { name: 'Sign up', schema } },
			idPrefix: 'test'
		});
		const preview = page.getByRole('group', { name: 'Form preview' });
		await expect.element(preview).toBeInTheDocument();
		await expect.element(preview.getByText('Sign up')).toBeInTheDocument();
		await expect.element(page.getByLabelText('Email *')).toBeDisabled();
		await expect.element(page.getByLabelText('Kind')).toBeDisabled();

		await page.getByRole('button', { name: 'Show JSON' }).click();
		await expect.element(preview).not.toBeInTheDocument();
		await expect.element(page.getByText(/"format": "email"/)).toBeInTheDocument();

		await page.getByRole('button', { name: 'Show Preview' }).click();
		await expect.element(page.getByRole('group', { name: 'Form preview' })).toBeInTheDocument();
	});

	it('falls back to the JSON for a form it can’t draw', async () => {
		await render(CallInput, {
			call: { id: 'c2', name: 'create_form_draft', input: { name: 'Broken', schema: 'nope' } },
			idPrefix: 'test'
		});
		await expect.element(page.getByText(/This form can't be previewed/)).toBeInTheDocument();
		await expect.element(page.getByText(/"schema": "nope"/)).toBeInTheDocument();
		await expect.element(page.getByRole('button', { name: 'Show JSON' })).not.toBeInTheDocument();
	});

	it('shows other calls as JSON', async () => {
		await render(CallInput, {
			call: { id: 'c3', name: 'create_script_draft', input: { key: 'greet' } },
			idPrefix: 'test'
		});
		await expect.element(page.getByText(/"key": "greet"/)).toBeInTheDocument();
		await expect.element(page.getByRole('group', { name: 'Form preview' })).not.toBeInTheDocument();
	});
});

import { page } from 'vitest/browser';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from 'vitest-browser-svelte';
import type { EditorContext } from './context.ts';
import StepPanel from './StepPanel.svelte';

function editorWith(step: Record<string, unknown>) {
	const editor: EditorContext = $state({
		document: { apiVersion: 'usehuxley.io/v1', kind: 'Workflow', spec: { steps: [step] } },
		selected: ['spec', 'steps', 0],
		readonly: false,
		select() {},
		changed() {},
		problems: () => [],
		problemsWithin: () => [],
		actions: [],
		orgId: 'org-1'
	});
	return editor;
}

const step = (extra: Record<string, unknown> = {}) => ({
	id: 'watch',
	type: 'graphql.request',
	api: 'live',
	with: {
		query: 'subscription { ticketCreated { id } }',
		subscription: { events: 50, seconds: 60 },
		...extra
	}
});

afterEach(() => vi.unstubAllGlobals());

describe('Try Subscription', () => {
	it('tries the step within a try’s bounds and shows the events', async () => {
		const calls: { url: string; body: Record<string, unknown> }[] = [];
		vi.stubGlobal(
			'fetch',
			vi.fn((url: string, init?: RequestInit) => {
				if (url.includes('subscription-try')) {
					const body = JSON.parse(typeof init?.body === 'string' ? init.body : '{}') as Record<
						string,
						unknown
					>;
					calls.push({ url, body });
					return Promise.resolve(
						Response.json({
							result: {
								ok: true,
								events: [{ ticketCreated: { id: '1' } }],
								ended: 'events',
								errors: [],
								millis: 12
							},
							message: null
						})
					);
				}
				return Promise.resolve(Response.json([]));
			})
		);
		await render(StepPanel, { editor: editorWith(step({ variables: { org: 'acme' } })) });
		await page.getByRole('button', { name: 'Try Subscription' }).click();
		await expect.element(page.getByText(/1 event\s+in\s+12\s+ms/)).toBeInTheDocument();
		expect(calls).toHaveLength(1);
		expect(calls[0].body).toMatchObject({
			orgId: 'org-1',
			api: 'live',
			query: 'subscription { ticketCreated { id } }',
			variables: { org: 'acme' },
			events: 10,
			seconds: 15
		});
	});

	it('can’t be tried with expressions only a run fills in', async () => {
		vi.stubGlobal(
			'fetch',
			vi.fn(() => Promise.resolve(Response.json([])))
		);
		await render(StepPanel, {
			editor: editorWith(step({ headers: { Authorization: '{{ secrets.token }}' } }))
		});
		await expect.element(page.getByRole('button', { name: 'Try Subscription' })).toBeDisabled();
		await expect.element(page.getByText(/test it in a run\s+instead/)).toBeInTheDocument();
	});

	it('isn’t offered for a plain query', async () => {
		vi.stubGlobal(
			'fetch',
			vi.fn(() => Promise.resolve(Response.json([])))
		);
		await render(StepPanel, {
			editor: editorWith({
				id: 'q',
				type: 'graphql.request',
				api: 'live',
				with: { query: '{ me { id } }' }
			})
		});
		await expect
			.element(page.getByRole('button', { name: 'Try Subscription' }))
			.not.toBeInTheDocument();
	});
});

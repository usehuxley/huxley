import { expect, test, type Browser, type Page } from '@playwright/test';
import { signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openNew, openNewWorkflow } from '#lib/testing/lists.ts';
import { openFromMenu } from '../lib/testing/nav.ts';
import { openMore, publishVersion } from '#lib/testing/workflows.ts';

// Full-stack: needs the API (with its workers) and a bootstrapped owner.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;

async function signIn(browser: Browser): Promise<Page> {
	const page = await (await browser.newContext()).newPage();
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
	return page;
}

/** The fields on the designer's canvas (the buttons that select them). */
const fieldCards = (page: Page) =>
	page.getByRole('list', { name: 'Fields' }).getByRole('button', { name: /^Field / });

/** Adds a field of a kind ("Text", "Choice"…) at the end; it's then selected. */
async function addField(page: Page, kind: string) {
	await page.getByRole('button', { name: 'Add a field at the end' }).click();
	await page
		.getByRole('group', { name: 'Field types' })
		.getByRole('button', { name: new RegExp(`^${kind} `) })
		.click();
}

/** Removes every field (a new form has a starter one). */
async function clearFields(page: Page) {
	const cards = fieldCards(page);
	while ((await cards.count()) > 0) {
		await cards.first().click();
		await page.getByRole('button', { name: 'Remove This Field' }).click();
	}
}

test.describe('forms', () => {
	test.skip(!ownerEmail || !ownerPassword, 'set E2E_EMAIL and E2E_PASSWORD');

	test('a form starts the workflow that listens for it', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const formName = `Laptop request ${suffix}`;
		const formKey = `laptop-request-${suffix}`;

		// Create the form and give it two fields, in its YAML (JSON is YAML too).
		await openFromMenu(page, 'Forms');
		await openNew(page, 'form');
		await page.getByLabel('Name').fill(formName);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(formName);
		// Design, Code and Preview switch at the designer's top right.
		await expect(
			page.getByRole('region', { name: 'Form designer' }).getByRole('radio', { name: 'Design' })
		).toHaveAttribute('aria-checked', 'true');
		await page.getByRole('radio', { name: 'Code' }).click();
		await expect(page.getByRole('radio', { name: 'Code' })).toHaveAttribute('aria-checked', 'true');
		await page.getByLabel('Definition').fill(
			JSON.stringify({
				schema: {
					type: 'object',
					required: ['name', 'seats'],
					properties: {
						name: { type: 'string', title: 'Who is it for?' },
						seats: { type: 'integer', title: 'How many?', minimum: 1 }
					}
				}
			})
		);
		await expect(page.getByLabel('How many?')).toBeVisible();
		await page.getByRole('button', { name: 'Save Draft', exact: true }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		// The designer shows them.
		await page.getByRole('radio', { name: 'Design' }).click();
		await expect(fieldCards(page)).toHaveCount(2);
		// Published, it's what people fill in.
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// A workflow that listens for it.
		await gotoHydrated(page, '/workflows');
		await openNewWorkflow(page);
		await page.getByLabel('Name').fill(`Laptops ${suffix}`);
		await page.getByLabel('Key', { exact: true }).fill(`laptops-${suffix}`);
		await page.getByRole('button', { name: 'Create' }).click();
		await page.getByRole('radio', { name: 'Code' }).click();
		await page.getByRole('textbox', { name: 'Workflow YAML' }).fill(`apiVersion: usehuxley.io/v1
kind: Workflow
metadata: { key: laptops-${suffix}, name: Laptops ${suffix} }
spec:
  triggers: [ { type: form, form: ${formKey} } ]
  inputs:
    type: object
    required: [name, seats]
    properties: { name: { type: string }, seats: { type: integer } }
  steps:
    - { id: order, type: transform, output: "{{ inputs.seats }} for {{ inputs.name }}" }
  outputs: { order: "{{ steps.order.output }}" }
`);
		await page.getByRole('button', { name: 'Save Draft' }).click();
		await expect(page.getByText('Draft saved. It is ready to publish.')).toBeVisible();
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// Fill it in: a bad answer is pointed out, then it goes through.
		await gotoHydrated(page, '/forms');
		await page.getByRole('link', { name: formName }).click();
		await page.getByLabel('Who is it for?').fill('Ada');
		await page.getByLabel('How many?').fill('0');
		await page.getByRole('button', { name: 'Submit' }).click();
		await expect(page.getByRole('alert').filter({ hasText: 'minimum' }).first()).toBeVisible();
		await page.getByLabel('How many?').fill('2');
		await page.getByRole('button', { name: 'Submit' }).click();
		await expect(page.getByText('Started 1 workflow run(s):')).toBeVisible();
		await page.getByRole('link', { name: 'View Run' }).click();
		await expect(page.getByText('Succeeded').first()).toBeVisible({ timeout: 20_000 });
		await expect(page.getByLabel('Run outputs')).toContainText('"order": "2 for Ada"');
	});

	test('the designer makes a form without JSON', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const formName = `Onboarding ${suffix}`;
		await gotoHydrated(page, '/forms');
		await openNew(page, 'form');
		await page.getByLabel('Name').fill(formName);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(formName);
		await clearFields(page);
		const panel = page.getByRole('group', { name: 'Field settings' });

		// A required text field: its label names it.
		await addField(page, 'Text');
		await panel.getByLabel('Label').fill('Full name');
		await expect(panel.getByLabel('Name in workflows')).toHaveValue('full_name');
		await panel.getByLabel('Required').check();
		await expect(page.getByRole('button', { name: 'Field Full name' })).toBeVisible();

		// A choice, which needs choices to save.
		await addField(page, 'Choice');
		await panel.getByLabel('Label').fill('Department');
		await panel.getByRole('button', { name: 'Remove choice 2' }).click();
		await panel.getByRole('button', { name: 'Remove choice 1' }).click();
		await expect(panel.getByRole('alert')).toHaveText('Add at least one choice.');
		await expect(page.getByRole('button', { name: 'Save Draft', exact: true })).toBeDisabled();
		await panel.getByRole('button', { name: 'Add a Choice' }).click();
		await panel.getByLabel('Choice 1', { exact: true }).fill('Sales');
		await panel.getByRole('button', { name: 'Add a Choice' }).click();
		await panel.getByLabel('Choice 2', { exact: true }).fill('Support');

		// Department first: dragged above Full name, then down and up again.
		await page
			.getByRole('listitem')
			.filter({ has: page.getByRole('button', { name: 'Field Department' }) })
			.dragTo(
				page
					.getByRole('listitem')
					.filter({ has: page.getByRole('button', { name: 'Field Full name' }) }),
				{ targetPosition: { x: 40, y: 4 } }
			);
		await expect(fieldCards(page).first()).toHaveAccessibleName('Field Department');
		const tools = page.getByRole('toolbar', { name: 'Department tools' });
		await tools.getByRole('button', { name: 'Move Down' }).click();
		await expect(fieldCards(page).first()).toHaveAccessibleName('Field Full name');
		await tools.getByRole('button', { name: 'Move Up' }).click();
		await expect(fieldCards(page).first()).toHaveAccessibleName('Field Department');

		// Preview fills it in for real.
		await page.getByRole('radio', { name: 'Preview' }).click();
		await expect(page.locator('#preview-full_name')).toBeVisible();
		await page.getByRole('radio', { name: 'Design' }).click();

		await page.getByRole('button', { name: 'Save Draft', exact: true }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		// Published, it's what people fill in.
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// Renamed from the title, at once; where it's offered stays.
		await page.getByRole('button', { name: 'Rename or describe the form' }).click();
		const rename = page.getByRole('dialog', { name: 'Name and Description' });
		await rename.getByLabel('Name').fill(`${formName} v2`);
		await rename.getByLabel('Description').fill('For new starters.');
		await rename.getByRole('button', { name: 'Save' }).click();
		await expect(rename).toBeHidden();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`${formName} v2`);
		await expect(page.getByRole('button', { name: 'Form settings' })).toContainText(
			'For new starters.'
		);
		await page.getByRole('button', { name: 'Rename or describe the form' }).click();
		await rename.getByLabel('Name').fill(formName);
		await rename.getByRole('button', { name: 'Save' }).click();
		await expect(rename).toBeHidden();

		// The YAML behind it.
		await page.getByRole('radio', { name: 'Code' }).click();
		await expect(page.getByLabel('Definition')).toContainText('department:');
		const schema = JSON.parse(await page.locator('input[name="schema"]').inputValue()) as {
			required: string[];
			properties: Record<string, unknown>;
		};
		expect(schema.required).toEqual(['full_name']);
		expect(schema.properties.department).toEqual({
			type: 'string',
			title: 'Department',
			enum: ['Sales', 'Support']
		});

		// People see it in that order.
		await gotoHydrated(page, '/forms');
		await page.getByRole('link', { name: formName }).click();
		await expect(page.getByLabel('Department')).toBeVisible();
		await expect(page.getByLabel('Full name *')).toBeVisible();
	});

	test('a question shows only when an earlier answer calls for it', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const formName = `Equipment ${suffix}`;
		await gotoHydrated(page, '/forms');
		await openNew(page, 'form');
		await page.getByLabel('Name').fill(formName);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(formName);
		await clearFields(page);
		const panel = page.getByRole('group', { name: 'Field settings' });

		await addField(page, 'Checkbox');
		await panel.getByLabel('Label').fill('Needs a laptop');
		await addField(page, 'Text');
		await panel.getByLabel('Label').fill('Laptop model');
		await panel.getByLabel('Required').check();
		await panel.getByLabel('Show only when').selectOption('needs_a_laptop');
		await panel.getByLabel('…is').fill('true');
		await expect(page.getByRole('list', { name: 'Fields' })).toContainText(
			'shown when needs_a_laptop is true'
		);
		// The preview follows the rule.
		await page.getByRole('radio', { name: 'Preview' }).click();
		await expect(page.locator('#preview-laptop_model')).toBeHidden();
		await page.locator('#preview-needs_a_laptop').check();
		await expect(page.locator('#preview-laptop_model')).toBeVisible();
		await page.getByRole('button', { name: 'Save Draft', exact: true }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		// Published, it's what people fill in.
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// Filling it in: hidden, then asked, and not required while hidden.
		await gotoHydrated(page, '/forms');
		await page.getByRole('link', { name: formName }).click();
		await expect(page.getByLabel('Laptop model *')).toBeHidden();
		await page.getByRole('button', { name: 'Submit' }).click();
		await expect(
			page.getByText('Saved. No workflows are listening for this form yet.')
		).toBeVisible();
	});

	test('headers, callouts and the other controls', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		const formName = `Callback ${suffix}`;
		await gotoHydrated(page, '/forms');
		await openNew(page, 'form');
		await page.getByLabel('Name').fill(formName);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(formName);
		await clearFields(page);
		const panel = page.getByRole('group', { name: 'Field settings' });

		await addField(page, 'Header');
		await panel.getByLabel('Title').fill('About the call');
		await panel.getByLabel('Text').fill('We ring you back.');
		await addField(page, 'Phone number');
		await panel.getByLabel('Label').fill('Phone');
		await panel.getByLabel('Required').check();
		await addField(page, 'Time');
		await panel.getByLabel('Label').fill('Best time');
		await addField(page, 'Divider');
		await addField(page, 'Switch');
		await panel.getByLabel('Label').fill('Urgent');
		await addField(page, 'Callout');
		await panel.getByLabel('Look').selectOption('warning');
		await expect(panel.getByRole('alert')).toHaveText('Write what the callout says.');
		await panel.getByLabel('Text').fill('Urgent calls cost extra.');
		await panel.getByLabel('Show only when').selectOption('urgent');
		await panel.getByLabel('…is').fill('true');
		await addField(page, 'Slider');
		await panel.getByLabel('Label').fill('Rating');
		await panel.getByLabel('Highest').fill('5');
		await panel.getByLabel('Lowest').fill('1');
		await expect(page.getByRole('button', { name: 'Field About the call' })).toBeVisible();

		await page.getByRole('button', { name: 'Save Draft', exact: true }).click();
		await expect(page.getByText('Draft saved.')).toBeVisible();
		await publishVersion(page, 1);
		await expect(page.getByText('Version 1 published')).toBeVisible();

		// What's behind it (the YAML view; the saved schema is JSON): questions in
		// the schema, the rest in the hints.
		await page.getByRole('radio', { name: 'Code' }).click();
		const schema = JSON.parse(await page.locator('input[name="schema"]').inputValue()) as {
			properties: Record<string, Record<string, unknown>>;
		};
		expect(Object.keys(schema.properties)).toEqual(['phone', 'best_time', 'urgent', 'rating']);
		expect(schema.properties.rating).toMatchObject({ type: 'integer', minimum: 1, maximum: 5 });
		expect(schema.properties.best_time).toMatchObject({ format: 'time' });

		// Filling it in.
		await gotoHydrated(page, '/forms');
		await page.getByRole('link', { name: formName }).click();
		await expect(page.getByRole('heading', { name: 'About the call' })).toBeVisible();
		await expect(page.getByText('We ring you back.')).toBeVisible();
		await expect(page.getByText('Urgent calls cost extra.')).toBeHidden();
		await page.getByRole('switch', { name: 'Urgent' }).click();
		await expect(page.getByRole('switch', { name: 'Urgent' })).toHaveAttribute(
			'aria-checked',
			'true'
		);
		await expect(page.getByRole('note')).toHaveText('Urgent calls cost extra.');
		await page.getByLabel('Phone *').fill('+44 20 7946 0000');
		await page.getByLabel('Best time').fill('14:30');
		await page.getByLabel('Rating').fill('4');
		await page.getByRole('button', { name: 'Submit' }).click();
		await expect(
			page.getByText('Saved. No workflows are listening for this form yet.')
		).toBeVisible();
	});

	test('anyone with a public link can fill a form in', async ({ browser }) => {
		const page = await signIn(browser);
		const suffix = Date.now().toString(36);
		await gotoHydrated(page, '/forms');
		await openNew(page, 'form');
		await page.getByLabel('Name').fill(`Visitor ${suffix}`);
		await page.getByRole('button', { name: 'Create' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Visitor ${suffix}`);
		await publishVersion(page, 1);
		await openMore(page, 'Public Links…');
		await page.getByLabel('Link name').fill('Website');
		await page.getByRole('button', { name: 'Make a Link' }).click();
		const url = (await page.getByTestId('form-link').textContent())!.trim();
		expect(url).toContain('/f/hxf_');

		// A visitor, signed out.
		const visitor = await (await browser.newContext()).newPage();
		await gotoHydrated(visitor, url);
		await expect(visitor.getByRole('heading', { level: 1 })).toHaveText(`Visitor ${suffix}`);
		await visitor.getByRole('textbox').first().fill('Ada');
		await visitor.getByRole('button', { name: 'Send' }).click();
		await expect(visitor.getByText('Thanks, your answers were sent.')).toBeVisible();

		// Turned off: the link stops working.
		await expect(page.getByText('last used never')).toBeVisible();
		await reloadHydrated(page);
		await openMore(page, 'Public Links…');
		await page.getByRole('button', { name: 'Turn Off' }).click();
		await expect(page.getByText('The link no longer works.')).toBeVisible();
		const gone = await gotoHydrated(visitor, url);
		expect(gone?.status()).toBe(404);
	});
});

import { expect, request, test, type APIResponse, type Page } from '@playwright/test';
import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { openFromMenu } from '../lib/testing/nav.ts';

// Full-stack (ADR-096, ADR-097): frameworks, controls and programs. They
// turn the grc module on, so they stay out of the run where every module
// must stay off.
const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;
const preset = process.env.E2E_PRESET ?? 'automation';

async function signIn(page: Page) {
	await signInPage(page, ownerEmail, ownerPassword);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText(
		/^Good (morning|afternoon|evening), /
	);
}

async function ok<T>(response: Promise<APIResponse>) {
	const r = await response;
	expect(r.ok(), await r.text()).toBeTruthy();
	return (await r.json()) as T;
}

test.describe('compliance', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a control mapped to NIST CSF and an imported framework', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		await ok(api.post('/api/v1/grc/frameworks/builtin/nist-csf'));
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Frameworks');
		const installed = page.getByRole('list', { name: 'Installed frameworks' });
		await installed.getByRole('link', { name: 'NIST Cybersecurity Framework' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText('2.0');

		// Import a house framework from CSV.
		await openFromMenu(page, 'Frameworks');
		await page.getByRole('button', { name: 'Import a Framework' }).click();
		const dialog = page.getByRole('dialog', { name: 'Import a Framework' });
		await dialog.locator('#import-file').setInputFiles({
			name: 'house.csv',
			mimeType: 'text/csv',
			buffer: Buffer.from(
				`ref,title,statement,parent,assessable\nH,House rules,,,no\nH-1,MFA,"Every account uses MFA, no exceptions.",H,\n`
			)
		});
		await dialog.locator('#import-key').fill(`house-${stamp}`);
		await dialog.locator('#import-name').fill(`House rules ${stamp}`);
		await dialog.locator('#import-version').fill('1');
		await dialog.getByRole('button', { name: 'Import' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`House rules ${stamp}`);
		await expect(page.getByText('Every account uses MFA, no exceptions.')).toBeVisible();

		// A control, mapped to both.
		await openFromMenu(page, 'Controls');
		await page.getByRole('button', { name: 'Add a Control' }).click();
		const add = page.getByRole('dialog', { name: 'Add a Control' });
		await add.locator('#control-ref').fill(`IAM-${stamp}`);
		await add.locator('#control-name').fill('MFA for every user');
		await add.getByRole('button', { name: 'Add It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toContainText(`IAM-${stamp}`);

		await page.locator('#q').fill('PR.AA-03');
		await page.getByRole('button', { name: 'Search', exact: true }).click();
		const matches = page.getByRole('list', { name: 'Matching requirements' });
		await matches.getByRole('checkbox').first().check();
		await page.getByRole('button', { name: 'Map the Chosen Ones' }).click();
		await expect(page.getByRole('region', { name: /NIST Cybersecurity Framework/ })).toContainText(
			'PR.AA-03'
		);

		await page.locator('#q').fill('every account uses MFA');
		await page.getByRole('button', { name: 'Search', exact: true }).click();
		await matches.getByRole('checkbox').first().check();
		await page.getByRole('button', { name: 'Map the Chosen Ones' }).click();
		await expect(
			page.getByRole('region', { name: new RegExp(`House rules ${stamp}`) })
		).toContainText('H-1');
		await expect(page.getByText('in 2 frameworks')).toBeVisible();

		// The framework shows the control beside the requirement.
		await openFromMenu(page, 'Frameworks');
		await page
			.getByRole('list', { name: 'Installed frameworks' })
			.getByRole('link', { name: 'NIST Cybersecurity Framework' })
			.click();
		await page.locator('#q').fill('PR.AA-03');
		await page.getByRole('button', { name: 'Show', exact: true }).last().click();
		await expect(
			page.getByRole('list', { name: 'Requirements' }).getByRole('link', { name: `IAM-${stamp}` })
		).toBeVisible();
	});
});

test.describe('compliance programs', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a client program: implement a control, set applicability, export the SoA', async ({
		page
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const clinic = `Clinic ${stamp}`;
		await ok(api.post('/api/v1/orgs', { data: { parentId: root, kind: 'client', name: clinic } }));
		const framework = {
			format: 'huxley.framework/v1',
			key: `clinic-${stamp}`,
			name: `Clinic rules ${stamp}`,
			version: '1',
			requirements: [
				{ ref: 'C-1', title: 'MFA', statement: 'Every account uses MFA.' },
				{ ref: 'C-2', title: 'Paper', statement: 'Paper records are shredded.' }
			]
		};
		const imported = await ok<{ versionId: string }>(
			api.post('/api/v1/grc/frameworks/import', {
				multipart: {
					file: {
						name: 'clinic.json',
						mimeType: 'application/json',
						buffer: Buffer.from(JSON.stringify(framework))
					}
				}
			})
		);
		const reqs = await ok<{ id: string; ref: string }[]>(
			api.get(`/api/v1/grc/framework-versions/${imported.versionId}/requirements`)
		);
		const control = await ok<{ id: string }>(
			api.post('/api/v1/grc/controls', { data: { ref: `MFA-${stamp}`, name: 'MFA everywhere' } })
		);
		await ok(
			api.post(`/api/v1/grc/controls/${control.id}/mappings`, {
				data: { requirementIds: [reqs.find((r) => r.ref === 'C-1')!.id] }
			})
		);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Programs');
		await page.getByRole('button', { name: 'Start a Program' }).click();
		const start = page.getByRole('dialog', { name: 'Start a Compliance Program' });
		await start.locator('#program-org').selectOption({ label: clinic });
		await start.locator('#program-name').fill(`Clinic compliance ${stamp}`);
		await start.locator('#program-version').selectOption({ label: `Clinic rules ${stamp} 1` });
		await start.getByRole('button', { name: 'Start It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Clinic compliance ${stamp}`);
		await expect(page.getByLabel('Score')).toHaveText('0%');

		// Paper records don't apply here.
		await page.getByRole('tab', { name: 'Requirements' }).click();
		await page.getByRole('button', { name: 'Applicability of C-2' }).click();
		const decide = page.getByRole('dialog', { name: 'Does C-2 Apply?' });
		await decide.locator('#decide-choice').selectOption('no');
		await decide.locator('#decide-why').fill('No paper records');
		await decide.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText("Doesn't apply: No paper records")).toBeVisible();

		// The MFA control is in place, the client's responsibility shared.
		await page.getByRole('tab', { name: /^Controls/ }).click();
		await page.getByRole('button', { name: `Change MFA-${stamp}` }).click();
		const change = page.getByRole('dialog', { name: `MFA-${stamp} in This Program` });
		await change.locator('#impl-status').selectOption('implemented');
		await change.locator('#impl-responsibility').selectOption('shared');
		await change.getByRole('button', { name: 'Save' }).click();
		const matrix = page.getByRole('table', { name: 'Responsibility matrix' });
		await expect(matrix).toContainText('Implemented');
		await expect(matrix).toContainText('Shared');

		await page.getByRole('tab', { name: 'Overview' }).click();
		await expect(page.getByLabel('Score')).toHaveText('100%');

		const download = page.waitForEvent('download');
		await page.getByRole('link', { name: 'Statement of Applicability' }).click();
		const file = await download;
		const text = await (await file.createReadStream()).toArray();
		const csv = Buffer.concat(text).toString();
		expect(csv).toContain('C-2,Paper,no,No paper records,not_applicable,');
		expect(csv).toContain(`C-1,MFA,yes,,met,MFA-${stamp} (implemented)`);
	});
});

test.describe('compliance evidence', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a note, a file, and a workflow that records a control test', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const imported = await ok<{ versionId: string }>(
			api.post('/api/v1/grc/frameworks/import', {
				multipart: {
					file: {
						name: 'e.json',
						mimeType: 'application/json',
						buffer: Buffer.from(
							JSON.stringify({
								format: 'huxley.framework/v1',
								key: `ev-${stamp}`,
								name: `Evidence rules ${stamp}`,
								version: '1',
								requirements: [{ ref: 'E-1', statement: 'Use MFA.' }]
							})
						)
					}
				}
			})
		);
		const reqs = await ok<{ id: string }[]>(
			api.get(`/api/v1/grc/framework-versions/${imported.versionId}/requirements`)
		);
		const control = await ok<{ id: string }>(
			api.post('/api/v1/grc/controls', { data: { ref: `EV-${stamp}`, name: 'MFA for all' } })
		);
		await ok(
			api.post(`/api/v1/grc/controls/${control.id}/mappings`, {
				data: { requirementIds: [reqs[0].id] }
			})
		);
		const program = await ok<{ id: string }>(
			api.post('/api/v1/grc/programs', {
				data: {
					orgId: root,
					name: `Our own ${stamp}`,
					frameworks: [{ versionId: imported.versionId }]
				}
			})
		);
		const test = await ok<{ id: string }>(
			api.post(`/api/v1/grc/programs/${program.id}/tests`, {
				data: { controlId: control.id, name: `MFA check ${stamp}`, validityDays: 7 }
			})
		);
		// The test's workflow: here it always finds every account has MFA.
		const workflow = await api.post('/api/v1/workflows', {
			data: {
				orgId: root,
				document: {
					apiVersion: 'usehuxley.io/v1',
					kind: 'Workflow',
					metadata: { key: `mfa-check-${stamp}`, name: `MFA check ${stamp}` },
					spec: {
						steps: [
							{
								id: 'record',
								type: 'core.grc.record_test',
								with: {
									test_id: test.id,
									passed: true,
									summary: 'Every account has MFA.',
									data: { without_mfa: 0 }
								}
							}
						]
					}
				}
			}
		});
		expect(workflow.status(), await workflow.text()).toBe(201);
		const { id: workflowId } = (await workflow.json()) as { id: string };
		await api.post(`/api/v1/workflows/${workflowId}/publish`, { data: {} });
		const run = (await (
			await api.post(`/api/v1/workflows/${workflowId}/runs`, { data: {} })
		).json()) as { id: string };
		await expect
			.poll(
				async () =>
					((await (await api.get(`/api/v1/runs/${run.id}`)).json()) as { status: string }).status,
				{ timeout: 20_000 }
			)
			.toBe('succeeded');
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/compliance/programs/${program.id}/controls/${control.id}`);
		const evidence = page.getByRole('list', { name: 'Evidence' });
		await expect(evidence).toContainText(`MFA check ${stamp}: passed`);
		await expect(page.getByRole('list', { name: 'Control tests' })).toContainText('Passing');
		// The workflow that recorded it is now the test's.
		await expect(page.getByRole('list', { name: 'Control tests' })).toContainText(
			`runs MFA check ${stamp}`
		);

		// A note, then a file that replaces it.
		await page.locator('#evidence-title').fill('Checked in the admin center');
		await page.locator('#evidence-body').fill('Every user is enrolled.');
		await page.getByRole('button', { name: 'Keep It' }).click();
		await expect(evidence).toContainText('Checked in the admin center');
		await page.getByRole('button', { name: 'Replace Checked in the admin center' }).click();
		await page
			.getByRole('group', { name: 'Kind of evidence' })
			.getByRole('button', { name: 'File' })
			.click();
		await page.locator('#evidence-title').fill('MFA report');
		await page.locator('#evidence-file').setInputFiles({
			name: 'mfa.csv',
			mimeType: 'text/csv',
			buffer: Buffer.from('user,mfa\nada,yes\n')
		});
		await page.getByRole('button', { name: 'Keep It' }).click();
		await expect(evidence.getByRole('link', { name: 'MFA report' })).toBeVisible();
		await expect(evidence).toContainText('Replaced');

		const download = page.waitForEvent('download');
		await evidence.getByRole('link', { name: 'MFA report' }).click();
		expect((await download).suggestedFilename()).toBe('mfa.csv');
	});
});

test.describe('risks', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a risk is added, scored and treated', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		await api.dispose();

		await signIn(page);
		// Categories are a list kept from the Risks page.
		const category = `Resilience ${stamp}`;
		await openFromMenu(page, 'Risks');
		await page.getByRole('link', { name: 'Risk Categories' }).click();
		await page.waitForURL('**/compliance/risks/categories');
		await page.getByLabel('Add to Risk Categories').fill(category);
		await page.getByLabel('Add to Risk Categories').press('Enter');
		await expect(page.getByRole('list', { name: 'Risk Categories' })).toContainText(category);

		await openFromMenu(page, 'Risks');
		await page.getByRole('button', { name: 'Add a Risk' }).click();
		const add = page.getByRole('dialog', { name: 'Add a Risk' });
		await add.locator('#risk-title').fill(`No offsite backups ${stamp}`);
		await add.locator('#risk-likelihood').selectOption('4');
		await add.locator('#risk-impact').selectOption('5');
		await add.getByRole('button', { name: 'Add It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`No offsite backups ${stamp}`);
		await expect(page.getByText('Inherent Critical · 20')).toBeVisible();
		await expect(page.getByText('Above appetite')).toBeVisible();

		// Treated by transferring part of it to insurance.
		await page.locator('#rl').selectOption('2');
		await page.locator('#ri').selectOption('3');
		await page.locator('#treatment').selectOption('transfer');
		await page.locator('#transferred').fill('Cyber insurance, policy CY-1');
		await page.locator('#category').selectOption(category);
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText('Residual Medium · 6')).toBeVisible();
		await expect(page.locator('#category')).toHaveValue(category);
		await expect(page.getByText('Above appetite')).toHaveCount(0);

		await openFromMenu(page, 'Risks');
		await expect(page.getByRole('list', { name: 'Risks' })).toContainText(
			`No offsite backups ${stamp}`
		);
		await expect(page.getByRole('table', { name: 'Heat Map' })).toBeVisible();
	});

	test('the risks and controls lists search and filter, kept in the address', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		for (const [title, likelihood] of [
			[`Flood ${stamp}`, 5],
			[`Fire ${stamp}`, 1]
		] as const) {
			await ok(
				api.post('/api/v1/grc/risks', {
					data: { orgId: root, title, inherentLikelihood: likelihood, inherentImpact: 5 }
				})
			);
		}
		for (const [ref, name] of [
			[`SRCH-${stamp}-1`, 'Searchable MFA'],
			[`SRCH-${stamp}-2`, 'Searchable backups']
		]) {
			await ok(api.post('/api/v1/grc/controls', { data: { ref, name } }));
		}
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, '/compliance/risks');
		const risks = page.getByRole('list', { name: 'Risks' });
		await page.getByLabel('Search risks').fill(stamp);
		await expect(page).toHaveURL(new RegExp(`[?&]q=${stamp}`));
		await expect(risks.getByRole('listitem')).toHaveCount(2);
		await page.getByRole('button', { name: 'Appetite', exact: true }).click();
		await page
			.getByLabel('Filter by appetite')
			.getByRole('checkbox', { name: 'Above Appetite' })
			.click();
		await expect(page).toHaveURL(/[?&]over=on/);
		await expect(risks.getByRole('listitem')).toHaveCount(1);
		await expect(risks).toContainText(`Flood ${stamp}`);
		await reloadHydrated(page);
		await expect(page.getByLabel('Search risks')).toHaveValue(stamp);
		await expect(page.getByRole('button', { name: 'Appetite: Above Appetite' })).toBeVisible();
		await expect(page.getByRole('button', { name: 'Status: Open' })).toBeVisible();
		await expect(risks.getByRole('listitem')).toHaveCount(1);
		await page.getByRole('button', { name: 'Clear Filters' }).click();
		await expect(page).not.toHaveURL(/over=/);
		await expect(page.getByLabel('Search risks')).toHaveValue('');

		// Controls: searched on the server, and filtered by status.
		await openFromMenu(page, 'Controls');
		await page.locator('html[data-hydrated]').waitFor({ state: 'attached' });
		const controls = page.getByRole('list', { name: 'Controls' });
		await page.getByLabel('Search controls').fill(`SRCH-${stamp}`);
		await expect(page).toHaveURL(new RegExp(`[?&]q=SRCH-${stamp}`));
		await expect(controls.getByRole('listitem')).toHaveCount(2);
		await page.getByLabel('Search controls').fill(`SRCH-${stamp}-2`);
		await expect(controls.getByRole('listitem')).toHaveCount(1);
		await expect(controls).toContainText('Searchable backups');
		await page.getByRole('button', { name: 'Status', exact: true }).click();
		await page.getByLabel('Filter by status').getByRole('checkbox', { name: 'Inactive' }).click();
		await expect(page).toHaveURL(/[?&]status=inactive/);
		await expect(page.getByText('No controls match')).toBeVisible();
		await reloadHydrated(page);
		await expect(page.getByRole('button', { name: 'Status: Inactive' })).toBeVisible();
		await expect(page.getByLabel('Search controls')).toHaveValue(`SRCH-${stamp}-2`);
	});
});

test.describe('assessments', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a self-assessment raises a finding, tracked in the POA&M', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const imported = await ok<{ versionId: string }>(
			api.post('/api/v1/grc/frameworks/import', {
				multipart: {
					file: {
						name: 'a.json',
						mimeType: 'application/json',
						buffer: Buffer.from(
							JSON.stringify({
								format: 'huxley.framework/v1',
								key: `as-${stamp}`,
								name: `Assessed rules ${stamp}`,
								version: '1',
								requirements: [
									{ ref: 'A-1', title: 'Backups', statement: 'Back up daily.' },
									{ ref: 'A-2', title: 'Patching', statement: 'Patch monthly.' }
								]
							})
						)
					}
				}
			})
		);
		const program = await ok<{ id: string }>(
			api.post('/api/v1/grc/programs', {
				data: {
					orgId: root,
					name: `Assessed ${stamp}`,
					frameworks: [{ versionId: imported.versionId }]
				}
			})
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/compliance/programs/${program.id}?tab=assessments`);
		await page.getByRole('button', { name: 'Start an Assessment' }).click();
		const start = page.getByRole('dialog', { name: 'Start an Assessment' });
		await start.locator('#as-name').fill(`Q4 check ${stamp}`);
		await start.getByRole('button', { name: 'Start It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Q4 check ${stamp}`);

		const results = page.getByRole('list', { name: 'Assessment results' });
		await results.getByLabel('Result for A-1').selectOption('met');
		await results.getByLabel('Result for A-2').selectOption('not_met');
		await results.getByLabel('Notes for A-2').fill('Three servers months behind.');
		await page.getByRole('button', { name: 'Save Results' }).click();
		await expect(page.getByText('1 met, 0 partially, 1 not met')).toBeVisible();
		await page.getByRole('button', { name: 'Complete It' }).click();
		await expect(page.getByText('Completed · 50%')).toBeVisible();

		await gotoHydrated(page, `/compliance/programs/${program.id}?tab=findings`);
		const findings = page.getByRole('list', { name: 'Findings' });
		await expect(findings).toContainText('A-2 not met: Patching');
		await findings.getByRole('button', { name: /^Change A-2/ }).click();
		const dialog = page.getByRole('dialog', { name: 'Change the Finding' });
		await dialog.getByRole('button', { name: 'Add a Milestone' }).click();
		await dialog.getByLabel('Milestone', { exact: true }).fill('Patch the file servers');
		await dialog.locator('#f-status').selectOption('in_progress');
		await dialog.getByRole('button', { name: 'Save' }).click();
		await expect(findings).toContainText('0/1 milestones');

		const download = page.waitForEvent('download');
		await page.getByRole('link', { name: 'POA&M' }).click();
		const file = await download;
		const csv = Buffer.concat(await (await file.createReadStream()).toArray()).toString();
		expect(csv).toContain('A-2 not met: Patching');
		expect(csv).toContain('[ ] Patch the file servers');
	});
});

test.describe('questionnaires', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('an insurance questionnaire is answered from the program', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; name: string; parentId: string | null }[]>(
			api.get('/api/v1/orgs')
		);
		const root = orgs.find((o) => o.parentId === null)!;
		const control = await ok<{ id: string }>(
			api.post('/api/v1/grc/controls', {
				data: {
					ref: `EDR-${stamp}`,
					name: `Endpoint detection and response ${stamp}`,
					description: 'EDR agent on every laptop and server'
				}
			})
		);
		const program = await ok<{ id: string }>(
			api.post('/api/v1/grc/programs', { data: { orgId: root.id, name: `Insured ${stamp}` } })
		);
		await ok(
			api.put(`/api/v1/grc/programs/${program.id}/controls/${control.id}`, {
				data: { status: 'implemented', responsibility: 'msp', version: 0 }
			})
		);
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Questionnaires');
		await page.getByRole('button', { name: 'Start a Questionnaire' }).click();
		const add = page.getByRole('dialog', { name: 'Start a Questionnaire' });
		await add.locator('#q-org').selectOption(root.id);
		await add.locator('#q-program').selectOption(program.id);
		await add.locator('#q-name').fill(`Cyber renewal ${stamp}`);
		await add
			.locator('#q-questions')
			.fill(`Do you run endpoint detection and response (EDR ${stamp}) on every laptop?`);
		await add.getByRole('button', { name: 'Start It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Cyber renewal ${stamp}`);

		await page.getByRole('button', { name: 'Suggest Answers' }).click();
		const questions = page.getByRole('list', { name: 'Questions' });
		await expect(questions).toContainText(`Yes. Endpoint detection and response ${stamp}`);
		await questions.getByLabel('Use this').check();
		await page.getByRole('button', { name: 'Save Answers' }).click();
		await expect(page.getByText('1 of 1 answered')).toBeVisible();
		await page.getByRole('button', { name: 'Mark Submitted' }).click();
		await expect(page.getByText('Submitted', { exact: true })).toBeVisible();
	});
});

test.describe('auditor links', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('an auditor reads the program without signing in, until the link is off', async ({
		page,
		browser
	}) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		const orgs = await ok<{ id: string; parentId: string | null }[]>(api.get('/api/v1/orgs'));
		const root = orgs.find((o) => o.parentId === null)!.id;
		const imported = await ok<{ versionId: string }>(
			api.post('/api/v1/grc/frameworks/import', {
				multipart: {
					file: {
						name: 'u.json',
						mimeType: 'application/json',
						buffer: Buffer.from(
							JSON.stringify({
								format: 'huxley.framework/v1',
								key: `au-${stamp}`,
								name: `Audited rules ${stamp}`,
								version: '1',
								requirements: [{ ref: 'U-1', title: 'Logging', statement: 'Keep logs a year.' }]
							})
						)
					}
				}
			})
		);
		const reqs = await ok<{ id: string }[]>(
			api.get(`/api/v1/grc/framework-versions/${imported.versionId}/requirements`)
		);
		const control = await ok<{ id: string }>(
			api.post('/api/v1/grc/controls', { data: { ref: `LOG-${stamp}`, name: 'Central logging' } })
		);
		await ok(
			api.post(`/api/v1/grc/controls/${control.id}/mappings`, {
				data: { requirementIds: [reqs[0].id] }
			})
		);
		const program = await ok<{ id: string }>(
			api.post('/api/v1/grc/programs', {
				data: {
					orgId: root,
					name: `SOC 2 ${stamp}`,
					frameworks: [{ versionId: imported.versionId }]
				}
			})
		);
		await ok(
			api.post(`/api/v1/grc/programs/${program.id}/controls/${control.id}/evidence`, {
				data: { kind: 'note', title: `Retention set to 400 days ${stamp}`, body: 'In the SIEM.' }
			})
		);
		await api.dispose();

		await signIn(page);
		await gotoHydrated(page, `/compliance/programs/${program.id}?tab=details`);
		await page.locator('#audit-label').fill('Example Audit LLP');
		await page.getByRole('button', { name: 'Make a Link' }).click();
		const shown = page.getByLabel('New audit link');
		await expect(shown).toContainText('/audit/hxau_');
		const url = (await shown.textContent())!.trim();

		const auditor = await browser.newContext();
		const view = await auditor.newPage();
		await gotoHydrated(view, url);
		await expect(view.getByRole('heading', { level: 1 })).toHaveText(`SOC 2 ${stamp}`);
		await expect(view.getByText('Read-only audit view for Example Audit LLP')).toBeVisible();
		await expect(view.getByRole('table', { name: /Statement of Applicability/ })).toContainText(
			'U-1'
		);
		await expect(view.getByText(`Retention set to 400 days ${stamp}`)).toBeVisible();

		await expect(page.getByRole('list', { name: 'Audit links' })).toContainText(
			'Example Audit LLP'
		);
		await page.getByRole('button', { name: 'Turn Off' }).click();
		await expect(page.getByRole('list', { name: 'Audit links' })).toContainText('Ended');
		const after = await gotoHydrated(view, url);
		expect(after?.status()).toBe(404);
		await auditor.close();
	});
});

test.describe('policies', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a policy from a template is approved, published and read', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		// A staff team with one member, to ask as well as yourself.
		const reader = await api.post('/api/v1/users', {
			data: {
				email: `reader-${stamp}@example.com`,
				displayName: `Reader ${stamp}`,
				password: 'e2e reader passphrase'
			}
		});
		expect(reader.status(), await reader.text()).toBe(201);
		const readerId = ((await reader.json()) as { user: { id: string } }).user.id;
		const team = await api.post('/api/v1/teams', { data: { name: `Readers ${stamp}` } });
		expect(team.status(), await team.text()).toBe(201);
		const teamId = ((await team.json()) as { id: string }).id;
		const joined = await api.put(`/api/v1/teams/${teamId}/members/${readerId}`, { data: {} });
		expect(joined.ok(), await joined.text()).toBeTruthy();
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Policies');
		await page.getByRole('button', { name: 'Start a Policy' }).click();
		const add = page.getByRole('dialog', { name: 'Start a Policy' });
		await add.locator('#pol-template').selectOption('backup');
		await add.locator('#pol-title').fill(`Backup policy ${stamp}`);
		await add.getByRole('button', { name: 'Start It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Backup policy ${stamp}`);
		await expect(page.locator('#body')).toHaveValue(/At least three copies of data/);

		await page.getByRole('button', { name: 'Approve' }).click();
		await page.getByRole('button', { name: 'Publish' }).click();
		await expect(page.getByText('Version 1 published', { exact: true })).toBeVisible();
		await expect(page.getByRole('document', { name: 'Policy' })).toContainText('Backup policy');

		await page.getByLabel('Me', { exact: true }).check();
		await page.getByRole('group', { name: 'Staff teams' }).getByLabel(`Readers ${stamp}`).check();
		await page.getByRole('button', { name: 'Ask Them to Read It' }).click();
		await expect(page.getByText('Asked 2 people.')).toBeVisible();
		const attestations = page.getByRole('list', { name: 'Attestations' });
		await expect(attestations).toContainText('Not yet');
		await expect(attestations).toContainText(`Reader ${stamp}`);

		await openFromMenu(page, 'Policies to Read');
		const card = page
			.locator('section, div')
			.filter({ hasText: `Backup policy ${stamp}` })
			.first();
		await expect(card).toBeVisible();
		await page.getByRole('button', { name: "I've Read It" }).first().click();
		await expect(page.getByText('Recorded. Thank you.')).toBeVisible();
	});
});

test.describe('vendor risk', () => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'set E2E_EMAIL, E2E_PASSWORD, and HUXLEY_API_URL'
	);
	test.skip(preset === 'automation', 'modules stay off in this run');

	test('a vendor gets a SOC 2 report and a risk', async ({ page }) => {
		const stamp = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
		const api = await request.newContext({
			baseURL: apiUrl,
			extraHTTPHeaders: { 'x-requested-with': 'huxley' }
		});
		await signInApi(api, ownerEmail, ownerPassword);
		await ok(api.put('/api/v1/modules/grc', { data: { enabled: true } }));
		await api.dispose();

		await signIn(page);
		await openFromMenu(page, 'Vendor Risk');
		await page.getByRole('button', { name: 'Add a Vendor' }).click();
		const add = page.getByRole('dialog', { name: 'Add a Vendor' });
		await add.locator('#vendor-name').fill(`Backups ${stamp}`);
		await add.locator('#vendor-criticality').selectOption('critical');
		await add.locator('#vendor-service').fill('Offsite backup');
		await add.getByRole('button', { name: 'Add It' }).click();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText(`Backups ${stamp}`);
		const vendorUrl = page.url();

		await page.locator('#doc-title').fill('SOC 2 Type II');
		await page.locator('#doc-kind').selectOption('soc2_report');
		await page.locator('#doc-valid').fill('2020-01-31');
		await page.locator('#doc-file').setInputFiles({
			name: 'soc2.pdf',
			mimeType: 'application/pdf',
			buffer: Buffer.from('%PDF-1.4 soc2')
		});
		await page.getByRole('button', { name: 'Keep It' }).click();
		const docs = page.getByRole('list', { name: 'Documents' });
		await expect(docs).toContainText('SOC 2 Type II');
		await expect(docs).toContainText('Expired');

		await page.getByRole('link', { name: `Add a risk about Backups ${stamp}` }).click();
		const risk = page.getByRole('dialog', { name: 'Add a Risk' });
		await expect(risk.locator('#risk-vendor')).toHaveValue(/.+/);
		await risk.locator('#risk-title').fill(`Backup vendor breach ${stamp}`);
		await risk.getByRole('button', { name: 'Add It' }).click();
		await expect(page.locator('#vendor')).toHaveValue(/.+/);
		await gotoHydrated(page, vendorUrl);
		await expect(page.getByRole('list', { name: 'Vendor risks' })).toContainText(
			`Backup vendor breach ${stamp}`
		);

		// It's in the shared vendors directory, with its contact details there.
		await openFromMenu(page, 'Vendors');
		await page.getByRole('link', { name: `Backups ${stamp}` }).click();
		await expect(page.getByRole('tab', { name: 'Risk (1)' })).toBeVisible();
		await page.locator('#vendor-email').fill(`help@backups-${stamp}.example`);
		await page.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(page.getByText(`help@backups-${stamp}.example`).first()).toBeVisible();
	});
});

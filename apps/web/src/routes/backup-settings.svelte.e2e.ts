import { signInApi, signInPage, gotoHydrated, reloadHydrated } from '@usehuxley/e2e';
import { expect, request, test, type APIRequestContext } from '@playwright/test';

const ownerEmail = process.env.E2E_EMAIL;
const ownerPassword = process.env.E2E_PASSWORD;
const apiUrl = process.env.HUXLEY_API_URL;

async function signedInApi(): Promise<APIRequestContext> {
	const api = await request.newContext({
		baseURL: apiUrl,
		extraHTTPHeaders: { 'x-requested-with': 'huxley' }
	});
	await signInApi(api, ownerEmail, ownerPassword);
	return api;
}

async function rootOrg(api: APIRequestContext): Promise<string> {
	const orgs = (await (await api.get('/api/v1/orgs')).json()) as {
		id: string;
		parentId: string | null;
	}[];
	return (orgs.find((o) => !o.parentId) ?? orgs[0]).id;
}

// A post-quantum age public key, made with `huxley backup keygen`; its
// private key was thrown away.
const PUBLIC_KEY =
	'age1pq1h3v6xk4yglspgakv2f867ypnzsdzyv3fr3raxyk2hfdjqf6npa337l5rjr7ggqdqcjnnl7azmja920gcvpjwx6r4my7mvfnrjhfhgpdq9stghjlh89hrzxypq2asrchttmcf3smgtzjvgcmpseyml65xtaeenwzuc3934y9dtka85x9uv965zfqehgt3mzqgqc5masem5n5mp0fqtjjva77qwlgflznyxnfpv4qc65l7xgj79gqjjpatsag7gp0zulq553dy8ec6rdfredgzqd4q7f08j7nep0usnccfcuvqjjryr9glqpn4tdy5t2t2fwu626j8fpekfypann6nqsf8d2qyjpmlu3v4fakyckqnn908ylp8smdxu3wnpvn8ypaew6phn7eshnj5x60w9gwqekt898e4jvehxtuf4g9s92cl68kt4jdr4x38n3vsnjry2kn8przvcxl6nqwah2tt9ph8medtqaz2r8hueavm9rpe08rwdvnagvdsh8lzgna3jgzykwvd3fqwyepnnh04r9knyl2gyjsaxpd36kc2pnwugwatkd7kkgu95pp3t7aufq6xnv5ss3sue9rtwevaverfqxdgcrtzsm0evsdgvmyf4d390f2uhxag2kfctpnvqf2e59dhpavuzact99w4wa3qmu4384j9qwkj96dayjcztjuajp48zygcdnpkw7l3z9zuz57hu9fj2eyn447cnne4djrwv9s0qavjdrvh00xh869sk7mhc7sxdmru6u66kuqxhgsnkfecc9xhq4pujkg8z6vy8ds8q2re76eal8zkwsrvcmfmrtqgcut95za3jc5dndmpslm6055cnzqhytzpctys6vwqsy0gdga6rqlkeq3kkyvuq0kynxzse0klxnqrs3g0cjg0z95jqchng4xftr8mcp0sxaqru39ur0j2n4ehwl4n6gr588rt7u94f58pyxnnq3shxn8guw7xehg8eqdgqgygpjysldas47vnelntldzvjeut2h6p49gmneq9ewf2xfu8flps038w29yud2pmfhrnaxq42evujhcmk3e9kv5xlpg4mry5jhz4yxkzn88dl9sv0z9pk6qhnwa6nqar9fenwvx2urwtljjn2frw33ycxk4pqe5qy8tcrsu905yujrnczf449ws4nyxpvu5c2nkl5hpcdyptlgdcaaag8ytz0cq5wewwrnyefxpsrs3fhq850evr52hkedxsl59qnmmpagx996pf26ngjgwv9cjgsmwppedrtwfyergwnx6uaamse4egg6v6269nwz87wsvt77g4lncpk5ykj0ylq9fdt8psfsgjqsygjgz2vsc7kyyy83r9h9dkrcm90zczggjx2jerqrzfs24cwz540f7r9n78hfhpw97vupmx8vwg26npcdwnpj6gs90akk2yj9237u3rjc9e83rfcwcjna35xwm8qnq5hq8j4qp3xg87cs3naycmttyhrcmq0g9y5utrgj5phnqxuhcy059hk8x7rs6w9fp4czfcn2gh9mmrgw3xmjfac6j3ux2ny4uhkth52zc7pd2fxk3r96ysaeypffjrvrnm428cnsel6mmmp3ft0p5t8s5y6fyftazqs04vjwwvgn595pyscyrurnqd04cul52crs4lcl83x5ms4g3yuzgxghe6frx0xa6g9sm6qgm55j9gxxxk204shf8j8zy8qyplgvqh67wm54nzjphd4xzs3yg56rrc0a0tv3d5k3qw9d77fy2ut24pslcprtqxtzs92se04yd356yuza4z2trqzs0ug3lfgzn9dejsyadfs5gdq4kju9yty0ljhq97kryzqu8ur52dpjhvftrlaxdm9k4vs48nkz7aeyad0phnmvcuswddgtpdzkxh4yw2fxc0vsallazxc58nudhnk5c9uyn0wy60waxy';

test('owners set up backups and back up now', async ({ page }) => {
	test.skip(
		!ownerEmail || !ownerPassword || !apiUrl,
		'needs E2E_EMAIL, E2E_PASSWORD, HUXLEY_API_URL'
	);
	const api = await signedInApi();
	const root = await rootOrg(api);
	const key = `e2e-backups-${Date.now()}`;
	const created = await api.post('/api/v1/integrations/storage', {
		data: {
			orgId: root,
			key,
			provider: 's3',
			title: 'E2E Backups',
			url: 'https://s3.eu-central-1.wasabisys.com',
			region: 'eu-central-1',
			bucket: 'e2e-backups',
			credentials: { type: 'keys', accessKeyId: 'AKIAE2E', secretAccessKey: 'e2e' }
		}
	});
	expect(created.status()).toBe(201);
	const state = (await (await api.get('/api/v1/platform/backup')).json()) as {
		choices: { name: string }[];
	};
	expect(state.choices.some((d) => d.name === 'E2E Backups')).toBe(true);

	await signInPage(page, ownerEmail, ownerPassword);
	await gotoHydrated(page, '/settings/backups');
	await expect(page.getByRole('heading', { name: 'Backups', exact: true })).toBeVisible();
	const first = page.getByRole('group', { name: 'Destination 1' });
	await first.getByLabel('Storage', { exact: true }).selectOption({ label: 'E2E Backups' });
	await first.getByLabel('Folder', { exact: true }).fill('e2e/');
	// sc-328: a second destination, the same bucket's other folder.
	await page.getByRole('button', { name: 'Add Destination' }).click();
	const second = page.getByRole('group', { name: 'Destination 2' });
	await second.getByLabel('Storage', { exact: true }).selectOption({ label: 'E2E Backups' });
	await second.getByLabel('Folder', { exact: true }).fill('e2e-copy/');
	await page.getByLabel('All Files Every').fill('3');

	// A private key is refused.
	await page.getByLabel('Public Keys').fill('AGE-SECRET-KEY-PQ-1QQQQ');
	await page.getByRole('button', { name: 'Save' }).click();
	await expect(page.getByText(/private key/i).first()).toBeVisible();

	await page.getByLabel('Public Keys').fill(PUBLIC_KEY);
	await page.getByLabel('Schedule', { exact: true }).selectOption('weekly');
	await page.getByLabel('Day', { exact: true }).selectOption({ label: 'Sunday' });
	await page.getByLabel('Time', { exact: true }).fill('01:30');
	await page.getByLabel('Keep Backups').fill('7');
	await page.getByLabel('Back Up on Schedule').check();
	await expect(page.getByLabel('Include Encryption Keys')).not.toBeChecked();
	await page.getByLabel('Include Encryption Keys').check();
	await page.getByRole('button', { name: 'Save' }).click();
	await expect(page.getByText('Saved.')).toBeVisible();
	await expect(page.getByText(/Next backup/)).toBeVisible();

	await reloadHydrated(page);
	await expect(page.getByLabel('Schedule', { exact: true })).toHaveValue('weekly');
	await expect(page.getByLabel('Time', { exact: true })).toHaveValue('01:30');
	await expect(
		page.getByRole('group', { name: 'Destination 1' }).getByLabel('Folder', { exact: true })
	).toHaveValue('e2e/');
	await expect(
		page.getByRole('group', { name: 'Destination 2' }).getByLabel('Folder', { exact: true })
	).toHaveValue('e2e-copy/');
	await expect(page.getByLabel('All Files Every')).toHaveValue('3');
	await expect(page.getByLabel('Include Encryption Keys')).toBeChecked();

	await page.getByRole('button', { name: 'Back Up Now' }).click();
	await expect(page.getByText(/Backup queued/)).toBeVisible();
	const history = page.getByRole('list', { name: 'Backup history' });
	await expect(history.getByText('Back Up Now')).toBeVisible();

	// sc-328: test restores, with Test Restore Now once they're on.
	await expect(page.getByRole('button', { name: 'Test Restore Now' })).toHaveCount(0);
	await page.getByLabel('Test Restore on a Schedule').check();
	await page.getByLabel('Test Schedule (Cron)').fill('0 5 * * 6');
	await page.getByRole('button', { name: 'Save' }).click();
	await expect(page.getByText('Saved.')).toBeVisible();
	await expect(page.getByRole('button', { name: 'Test Restore Now' })).toBeVisible();
	await expect(page.getByText('No test restore yet.')).toBeVisible();

	// Turn it off again so the scheduler leaves the fake bucket alone.
	await page.getByLabel('Back Up on Schedule').uncheck();
	await page.getByLabel('Test Restore on a Schedule').uncheck();
	await page.getByRole('button', { name: 'Save' }).click();
	await expect(page.getByText('Saved.')).toBeVisible();
	await api.dispose();
});

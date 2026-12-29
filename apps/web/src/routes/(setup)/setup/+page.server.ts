import { error, fail, redirect, type RequestEvent } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { saveEmail, testEmail } from '#lib/email/settings.server.ts';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { SESSION_COOKIE } from '#lib/session.ts';
import type { Actions, PageServerLoad } from './$types';

/** The wizard's steps, in order (ADR-119; email: ADR-121; passkey: ADR-124). */
const STEPS = [
	'passkey',
	'account',
	'start',
	'company',
	'email',
	'modules',
	'packs',
	'registry'
] as const;
type Step = (typeof STEPS)[number];

function isStep(value: string | null): value is Step {
	return (STEPS as readonly string[]).includes(value ?? '');
}

function next(step: Step): string {
	const at = STEPS.indexOf(step);
	return at === STEPS.length - 1 ? '?step=finish' : `?step=${STEPS[at + 1]}`;
}

/** The root organization (the owning company), for the steps that need it. */
async function root(event: RequestEvent) {
	const orgs = (await api(event).GET('/api/v1/orgs')).data ?? [];
	const org = orgs.find((o) => !o.parentId) ?? orgs[0];
	if (!org) error(503, 'The instance has no organization yet.');
	return org;
}

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const me = await client.GET('/api/v1/auth/me');
	if (me.response.status === 401) {
		event.cookies.delete(SESSION_COOKIE, { path: '/' });
		// After Restore From Backup (sc-328) this session is gone with the
		// database it was in: sign in with an account from the backup.
		redirect(303, '/login?next=/setup');
	}
	if (!me.data) error(503, 'The Huxley API is unavailable. Try again shortly.');
	if (!me.data.setupRequired) {
		redirect(303, me.data.mfaSetupRequired ? '/passkey-setup' : '/');
	}
	// The first owner adds a passkey before anything else (ADR-124): the API
	// refuses the other steps' calls until they have one.
	if (me.data.mfaSetupRequired) {
		const methods = await client.GET('/api/v1/auth/methods');
		return {
			step: 'passkey' as const,
			steps: STEPS,
			user: me.data,
			passkeysEnabled: methods.data?.passkeys ?? false
		};
	}
	const [setupRes, emailRes] = await Promise.all([
		client.GET('/api/v1/setup'),
		client.GET('/api/v1/platform/email')
	]);
	const accountDone = Boolean(setupRes.data?.accountDoneAt);
	const emailSettings = emailRes.data ?? null;

	const asked = event.url.searchParams.get('step');
	// Nothing else until the owner has their own password. Then: restore
	// from a backup, or start new (sc-328).
	let step: Step | 'finish' = !accountDone
		? 'account'
		: asked === 'finish' || isStep(asked)
			? asked === 'account' || asked === 'passkey'
				? 'start'
				: asked
			: 'start';
	// Nor past email until it's set up: Huxley can't send a password reset
	// without it.
	const pastEmail = step === 'finish' || STEPS.indexOf(step) > STEPS.indexOf('email');
	if (pastEmail && !emailSettings?.configured) step = 'email';

	const base = { step, steps: STEPS, user: me.data };
	switch (step) {
		case 'account':
			return { ...base };
		case 'start': {
			const progress = (await client.GET('/api/v1/setup/restore')).data ?? null;
			return { ...base, restore: progress };
		}
		case 'company':
			return { ...base, company: await root(event) };
		case 'email':
			return { ...base, emailSettings };
		case 'modules':
			return { ...base, modules: (await client.GET('/api/v1/modules')).data ?? [] };
		case 'packs': {
			const org = await root(event);
			const [builtin, installed] = await Promise.all([
				client.GET('/api/v1/packs/builtin'),
				client.GET('/api/v1/packs', { params: { query: { orgId: org.id } } })
			]);
			return {
				...base,
				builtin: builtin.data ?? [],
				installed: (installed.data ?? []).map((p) => p.key)
			};
		}
		case 'registry': {
			const org = await root(event);
			const registries =
				(await client.GET('/api/v1/packs/registry', { params: { query: { orgId: org.id } } }))
					.data ?? [];
			return { ...base, registries };
		}
		case 'finish':
			return { ...base };
	}
};

/** Installs one pack from a review (`uploadId` and `version`) at the root. */
async function install(event: RequestEvent, orgId: string, uploadId: string, version: string) {
	const { error: problem } = await api(event).POST('/api/v1/packs/uploads/{id}/install', {
		params: { path: { id: uploadId } },
		body: { orgId, version }
	});
	return problem ? problemMessage(problem, 'it could not be installed') : null;
}

export const actions: Actions = {
	account: async (event) => {
		const form = await event.request.formData();
		const displayName = formString(form, 'displayName').trim();
		const currentPassword = formString(form, 'currentPassword');
		const newPassword = formString(form, 'newPassword');
		if (newPassword !== formString(form, 'confirmPassword')) {
			return fail(400, {
				displayName,
				errors: { confirmPassword: 'The new passwords do not match.' }
			});
		}
		const { response, error: problem } = await api(event).POST('/api/v1/setup/account', {
			body: { displayName, currentPassword, newPassword }
		});
		if (response.status !== 204) {
			const errors: Record<string, string> = {};
			if (isApiProblem(problem)) {
				for (const e of problem.errors ?? []) errors[e.pointer.replace(/^\//, '')] = e.message;
			}
			if (Object.keys(errors).length === 0) {
				errors.form = problemMessage(problem, 'Could not save that. Try again.');
			}
			return fail(response.status, { displayName, errors });
		}
		redirect(303, next('account'));
	},

	/** Restore From Backup (sc-328): this new instance becomes the backup's. */
	restore: async (event) => {
		const form = await event.request.formData();
		const text = (k: string) => formString(form, k).trim();
		const provider = text('provider');
		const values = {
			provider,
			url: text('url'),
			accessKeyId: text('accessKeyId'),
			region: text('region'),
			endpoint: text('endpoint'),
			accountName: text('accountName')
		};
		if (form.get('confirm') !== 'on') {
			return fail(400, {
				restoreValues: values,
				errors: { confirm: 'Tick this to replace everything here with the backup.' }
			});
		}
		const azure = provider === 'azure';
		const { response, error: problem } = await api(event).POST('/api/v1/setup/restore', {
			body: {
				url: values.url,
				accessKeyId: azure ? '' : values.accessKeyId,
				secretAccessKey: azure ? '' : formString(form, 'secretAccessKey'),
				region: azure ? '' : values.region,
				endpoint: azure ? '' : values.endpoint,
				accountName: azure ? values.accountName : '',
				accountKey: azure ? formString(form, 'accountKey') : '',
				privateKey: formString(form, 'privateKey'),
				includeFiles: form.has('includeFiles')
			}
		});
		if (response.status !== 202) {
			const errors: Record<string, string> = {};
			if (isApiProblem(problem)) {
				for (const e of problem.errors ?? []) errors[e.pointer.replace(/^\//, '')] = e.message;
			}
			if (Object.keys(errors).length === 0) {
				errors.form = problemMessage(problem, 'Could not start the restore.');
			}
			return fail(response.status, { restoreValues: values, errors });
		}
		redirect(303, '?step=start');
	},

	company: async (event) => {
		const form = await event.request.formData();
		const name = formString(form, 'name').trim();
		const org = await root(event);
		if (name && name !== org.name) {
			const { error: problem } = await api(event).PATCH('/api/v1/orgs/{id}', {
				params: { path: { id: org.id } },
				body: { name, version: org.version }
			});
			if (problem) {
				return fail(422, { message: problemMessage(problem, 'Could not rename the company.') });
			}
		}
		redirect(303, next('company'));
	},

	email: async (event) => {
		const result = await saveEmail(event);
		if ('status' in result) return result;
		redirect(303, next('email'));
	},

	emailTest: testEmail,

	modules: async (event) => {
		const form = await event.request.formData();
		const enabled = form.getAll('module').map(String);
		const { error: problem } = await api(event).PUT('/api/v1/setup/modules', {
			body: { enabled }
		});
		if (problem) {
			return fail(409, { message: problemMessage(problem, 'Could not set the modules.') });
		}
		redirect(303, next('modules'));
	},

	packs: async (event) => {
		const form = await event.request.formData();
		const org = await root(event);
		const failed: string[] = [];
		for (const key of form.getAll('pack').map(String)) {
			const [owner = '', name = ''] = key.split('/');
			const review = await api(event).POST('/api/v1/packs/builtin/{owner}/{name}', {
				params: { path: { owner, name }, query: { orgId: org.id } }
			});
			const why = review.data
				? await install(event, org.id, review.data.uploadId, review.data.version)
				: problemMessage(review.error, 'it could not be read');
			if (why) failed.push(`${key}: ${why}`);
		}
		if (failed.length) return fail(422, { failed });
		redirect(303, next('packs'));
	},

	registry: async (event) => {
		const form = await event.request.formData();
		const org = await root(event);
		const failed: string[] = [];
		for (const choice of form.getAll('pack').map(String)) {
			// `<registry>|<key>|<version>`
			const [registry = '', key = '', version = ''] = choice.split('|');
			const review = await api(event).POST('/api/v1/packs/registry/review', {
				params: { query: { orgId: org.id } },
				body: { registry: Number(registry), key, version }
			});
			const why = review.data
				? await install(event, org.id, review.data.uploadId, review.data.version)
				: problemMessage(review.error, 'it could not be downloaded');
			if (why) failed.push(`${key}: ${why}`);
		}
		if (failed.length) return fail(422, { failed });
		redirect(303, next('registry'));
	},

	finish: async (event) => {
		const { error: problem } = await api(event).POST('/api/v1/setup/complete');
		if (problem) {
			return fail(409, { message: problemMessage(problem, 'Could not finish setup.') });
		}
		redirect(303, '/');
	}
};

import { fail } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { cronOf } from './schedule.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const client = api(event);
	const [state, runs] = await Promise.all([
		client.GET('/api/v1/platform/backup'),
		client.GET('/api/v1/platform/backup/runs', { params: { query: { limit: 20 } } })
	]);
	return { backup: state.data ?? null, runs: runs.data ?? [] };
};

export const actions: Actions = {
	save: async (event) => {
		const form = await event.request.formData();
		const text = (k: string) => formString(form, k).trim();
		const keepDays = text('keepDays');
		const schedule = cronOf({
			frequency: text('frequency'),
			time: text('time'),
			weekday: text('weekday'),
			cron: text('cron')
		});
		// Destination rows: `destination-<n>-<field>`, in the form's order.
		const rows = [
			...new Set(
				[...form.keys()]
					.map((k) => /^destination-(\d+)-/.exec(k)?.[1])
					.filter((n): n is string => n !== undefined)
			)
		];
		const destinations = rows
			.map((n) => ({
				id: text(`destination-${n}-id`) || null,
				integrationId: text(`destination-${n}-integrationId`),
				connectionId: text(`destination-${n}-connectionId`),
				bucket: text(`destination-${n}-bucket`) || null,
				prefix: text(`destination-${n}-prefix`)
			}))
			.filter((d) => d.integrationId);
		const fullEvery = Number(text('fullEvery') || '7');
		const { data, error, response } = await api(event).PUT('/api/v1/platform/backup', {
			body: {
				enabled: form.has('enabled'),
				destinations,
				fullEvery,
				recipients: text('recipients')
					.split('\n')
					.map((l) => l.trim())
					.filter(Boolean),
				includeFiles: form.has('includeFiles'),
				schedule,
				timezone: text('timezone') || 'UTC',
				keepCount: Number(text('keepCount')),
				keepDays: keepDays ? Number(keepDays) : null,
				testRestores: form.has('testRestores'),
				includeKeys: form.has('includeKeys'),
				testSchedule: text('testSchedule') || '0 4 * * 0'
			}
		});
		if (!data) return fail(response.status, { message: problemMessage(error, 'Could not save.') });
		return { message: 'Saved.' };
	},
	run: async (event) => {
		const { data, error, response } = await api(event).POST('/api/v1/platform/backup/run');
		if (!data)
			return fail(response.status, { message: problemMessage(error, 'Could not start a backup.') });
		return { message: 'Backup queued: it starts within a minute.' };
	},
	test: async (event) => {
		const { data, error, response } = await api(event).POST('/api/v1/platform/backup/test');
		if (!data)
			return fail(response.status, {
				message: problemMessage(error, 'Could not start a test restore.')
			});
		return { message: 'Test restore queued: it starts within a minute.' };
	}
};

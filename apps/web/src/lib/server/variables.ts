import { fail, type RequestEvent } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { parseChoice } from '#lib/ai/choice.ts';

type Kind = 'string' | 'number' | 'bool' | 'json' | 'secret' | 'ai_model';

/** The organization's variables as it sees them (inherited ones included), or null without access. */
export async function loadVariables(event: RequestEvent, orgId: string) {
	const { data } = await api(event).GET('/api/v1/orgs/{id}/variables', {
		params: { path: { id: orgId } }
	});
	return data ?? null;
}

/**
 * The form actions behind OrgVariables: setting a variable and removing
 * one. `orgOf` says which organization the form is about.
 */
export function variableActions(orgOf: (event: RequestEvent, form: FormData) => string) {
	return {
		variable: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const key = formString(form, 'key').trim();
			const kind = formString(form, 'type') as Kind;
			const raw = formString(form, 'value');
			let value: unknown = raw;
			if (kind === 'number') {
				value = Number(raw);
				if (raw.trim() === '' || !Number.isFinite(value)) {
					return fail(400, { message: 'The value must be a number.' });
				}
			}
			if (kind === 'bool') value = ['true', 'yes', '1', 'on'].includes(raw.trim().toLowerCase());
			// A blank secret keeps the one already set.
			if (kind === 'secret' && raw === '') value = null;
			if (kind === 'json') {
				try {
					value = JSON.parse(raw);
				} catch {
					return fail(400, { message: 'The value must be valid JSON.' });
				}
			}
			if (kind === 'ai_model') {
				value = parseChoice(raw);
				if (!value) return fail(400, { message: 'Choose an AI provider.' });
			}
			const description = formString(form, 'description').trim();
			const { error: problem, response } = await api(event).PUT(
				'/api/v1/orgs/{id}/variables/{key}',
				{
					params: { path: { id: orgOf(event, form), key } },
					body: {
						type: kind,
						value,
						locked: form.get('locked') === 'on',
						description: description || null
					}
				}
			);
			if (response.status !== 204) {
				return fail(response.status, {
					message: problemMessage(problem, 'Could not save the variable.')
				});
			}
			return { message: `Saved ${key}.` };
		},

		clearVariable: async (event: RequestEvent) => {
			const form = await event.request.formData();
			const { error: problem, response } = await api(event).DELETE(
				'/api/v1/orgs/{id}/variables/{key}',
				{ params: { path: { id: orgOf(event, form), key: formString(form, 'key') } } }
			);
			if (response.status !== 204) {
				return fail(response.status, {
					message: problemMessage(problem, 'Could not remove the variable.')
				});
			}
			return { message: 'Removed.' };
		}
	};
}

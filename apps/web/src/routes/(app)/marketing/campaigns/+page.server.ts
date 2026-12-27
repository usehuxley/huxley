import { error, fail, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { installModulePack, modulePacks } from '#lib/server/modulePacks.ts';
import { problemMessage } from '#lib/server/problems.ts';
import { fieldErrors } from '#lib/sales/server.ts';
import { campaignBody } from '#lib/marketing/forms.ts';
import { CAMPAIGN_KINDS, CAMPAIGN_STATUSES } from '#lib/marketing/labels.ts';
import type { Actions, PageServerLoad } from './$types';

export const load: PageServerLoad = async (event) => {
	const params = event.url.searchParams;
	const status = CAMPAIGN_STATUSES.find((s) => s.value === params.get('status'))?.value;
	const kind = CAMPAIGN_KINDS.find((k) => k.value === params.get('kind'))?.value;
	const client = api(event);
	const [campaigns, orgs] = await Promise.all([
		client.GET('/api/v1/marketing/campaigns', {
			params: { query: { status, kind, q: params.get('q') || undefined } }
		}),
		client.GET('/api/v1/orgs')
	]);
	if (campaigns.response.status === 404) error(404, 'Marketing is turned off.');
	if (!campaigns.data) error(503, 'Could not load campaigns.');
	const { user } = await event.parent();
	return {
		setup: await modulePacks(event, 'marketing'),
		campaigns: campaigns.data,
		status: status ?? '',
		kind: kind ?? '',
		q: params.get('q')?.trim() ?? '',
		providers: (orgs.data ?? [])
			.filter((o) => o.kind === 'provider' && o.status === 'active')
			.map((o) => ({ value: o.id, label: o.name })),
		canManage: user.grantedPermissions.includes('marketing:manage')
	};
};

export const actions: Actions = {
	installModulePack,
	create: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/marketing/campaigns', {
			body: { orgId: formString(form, 'orgId'), campaign: campaignBody(form) }
		});
		if (!data) {
			return fail(response.status, {
				message: problemMessage(problem, 'Could not add the campaign.'),
				errors: fieldErrors(problem)
			});
		}
		redirect(303, `/marketing/campaigns/${data.id}`);
	}
};

import { error } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type RequirementStatus = components['schemas']['RequirementStatus'];
type ImplStatus = components['schemas']['ImplementationStatus'];
type Responsibility = components['schemas']['Responsibility'];
type ProgramStatus = components['schemas']['ComplianceProgramStatus'];

const TABS = ['overview', 'requirements', 'controls', 'details'] as const;
const STATUSES: RequirementStatus[] = ['met', 'partial', 'not_met', 'gap', 'not_applicable'];

export const load: PageServerLoad = async (event) => {
	const { user } = await event.parent();
	complianceAccess(user);
	const client = api(event);
	const id = event.params.id;
	const params = event.url.searchParams;
	const program = await client.GET('/api/v1/grc/programs/{id}', { params: { path: { id } } });
	if (!program.data) error(program.response.status === 404 ? 404 : 503, 'No such program.');
	const tab = TABS.find((t) => t === params.get('tab')) ?? 'overview';
	const frameworks = program.data.frameworks;
	const versionId =
		frameworks.find((f) => f.versionId === params.get('framework'))?.versionId ??
		frameworks[0]?.versionId;
	const status = STATUSES.find((s) => s === params.get('status'));
	const q = params.get('q')?.trim() || undefined;
	const [requirements, controls, catalog, signoff] = await Promise.all([
		versionId
			? client.GET('/api/v1/grc/programs/{id}/requirements', {
					params: { path: { id }, query: { versionId, status, q } }
				})
			: Promise.resolve({ data: [] }),
		client.GET('/api/v1/grc/programs/{id}/controls', { params: { path: { id } } }),
		client.GET('/api/v1/grc/frameworks'),
		client.GET('/api/v1/grc/programs/{id}/signoff', { params: { path: { id } } })
	]);
	const inProgram = new Set(frameworks.map((f) => f.versionId));
	return {
		program: program.data,
		tab,
		versionId: versionId ?? '',
		filters: { status: status ?? '', q: q ?? '' },
		requirements: requirements.data ?? [],
		controls: controls.data ?? [],
		signoff: signoff.data ?? null,
		addable: (catalog.data ?? []).flatMap((f) =>
			f.versions
				.filter((v) => !inProgram.has(v.id))
				.map((v) => ({
					id: v.id,
					label: `${f.name} ${v.version}${v.current ? '' : ' (older)'}`,
					profiles: v.profiles
				}))
		),
		canAssess: user.grantedPermissions.includes('grc:assess'),
		me: user.id
	};
};

async function setFramework(event: Parameters<Actions[string]>[0], form: FormData) {
	const { error: problem, response } = await api(event).POST(
		'/api/v1/grc/programs/{id}/frameworks',
		{
			params: { path: { id: event.params.id ?? '' } },
			body: {
				versionId: formString(form, 'versionId'),
				profileId: formString(form, 'profileId') || null
			}
		}
	);
	if (!response.ok) return failed(response.status, problem, 'Could not change it.');
	return { message: 'Saved.' };
}

export const actions: Actions = {
	requestSignoff: async (event) => {
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/programs/{id}/signoff-request',
			{ params: { path: { id: event.params.id } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not ask them.');
		return { message: 'Asked. The client sees it in their portal.' };
	},
	setFramework: async (event) => setFramework(event, await event.request.formData()),
	removeFramework: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/grc/programs/{id}/frameworks/{version_id}',
			{ params: { path: { id: event.params.id, version_id: formString(form, 'versionId') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not remove it.');
		return { message: 'Removed from the program.' };
	},
	applicability: async (event) => {
		const form = await event.request.formData();
		const choice = formString(form, 'applicable');
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/grc/programs/{id}/applicability', {
			params: { path: { id: event.params.id } },
			body: {
				requirementIds: form.getAll('requirementIds').map(String),
				applicable: choice === 'default' ? null : choice === 'yes',
				justification: formString(form, 'justification') || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not change it.');
		return { message: 'Saved.' };
	},
	setControl: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT(
			'/api/v1/grc/programs/{id}/controls/{control_id}',
			{
				params: { path: { id: event.params.id, control_id: formString(form, 'controlId') } },
				body: {
					status: formString(form, 'status') as ImplStatus,
					responsibility: formString(form, 'responsibility') as Responsibility,
					thirdParty: formString(form, 'thirdParty') || null,
					ownerId: formString(form, 'ownerId') || null,
					notes: formString(form, 'notes') || null,
					targetDate: formString(form, 'targetDate') || null,
					version: Number(formString(form, 'version'))
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	},
	details: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/grc/programs/{id}', {
			params: { path: { id: event.params.id } },
			body: {
				name: formString(form, 'name'),
				description: formString(form, 'description') || null,
				scope: formString(form, 'scope') || null,
				ownerId: formString(form, 'ownerId') || null,
				status: formString(form, 'status') as ProgramStatus,
				version: Number(formString(form, 'version'))
			}
		});
		if (!response.ok) return failed(response.status, problem, 'Could not save it.');
		return { message: 'Saved.' };
	}
};

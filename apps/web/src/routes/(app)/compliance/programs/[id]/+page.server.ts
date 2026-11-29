import { error, redirect } from '@sveltejs/kit';
import { formString } from '#lib/forms.ts';
import { api } from '#lib/server/api.ts';
import { complianceAccess, failed } from '#lib/compliance/server.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, PageServerLoad } from './$types';

type RequirementStatus = components['schemas']['RequirementStatus'];
type ImplStatus = components['schemas']['ImplementationStatus'];
type Responsibility = components['schemas']['Responsibility'];
type ProgramStatus = components['schemas']['ComplianceProgramStatus'];

const TABS = [
	'overview',
	'requirements',
	'controls',
	'requests',
	'assessments',
	'findings',
	'details'
] as const;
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
	const [
		requirements,
		controls,
		catalog,
		signoff,
		requests,
		contacts,
		assessments,
		findings,
		links
	] = await Promise.all([
		versionId
			? client.GET('/api/v1/grc/programs/{id}/requirements', {
					params: { path: { id }, query: { versionId, status, q } }
				})
			: Promise.resolve({ data: [] }),
		client.GET('/api/v1/grc/programs/{id}/controls', { params: { path: { id } } }),
		client.GET('/api/v1/grc/frameworks'),
		client.GET('/api/v1/grc/programs/{id}/signoff', { params: { path: { id } } }),
		client.GET('/api/v1/grc/programs/{id}/evidence-requests', { params: { path: { id } } }),
		user.activeModules.includes('crm') && user.grantedPermissions.includes('crm:read')
			? client.GET('/api/v1/orgs/{id}/contacts', { params: { path: { id: program.data.orgId } } })
			: Promise.resolve({ data: undefined }),
		client.GET('/api/v1/grc/programs/{id}/assessments', { params: { path: { id } } }),
		client.GET('/api/v1/grc/programs/{id}/findings', {
			params: { path: { id }, query: { closed: params.get('closed') === 'on' } }
		}),
		client.GET('/api/v1/grc/programs/{id}/audit-links', { params: { path: { id } } })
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
		requests: requests.data ?? [],
		assessments: assessments.data ?? [],
		auditLinks: links.data ?? [],
		findings: findings.data ?? [],
		closedFindings: params.get('closed') === 'on',
		canManageRisks: user.grantedPermissions.includes('risk:manage'),
		contacts: (contacts.data?.items ?? []).map((c) => ({
			value: c.id,
			label: `${c.firstName} ${c.lastName}`.trim() || (c.email ?? 'Contact')
		})),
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
	createAuditLink: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/programs/{id}/audit-links', {
			params: { path: { id: event.params.id } },
			body: { label: formString(form, 'label'), days: Number(formString(form, 'days') || '14') }
		});
		if (!data) return failed(response.status, problem, 'Could not make the link.');
		return {
			message: 'Link made. Copy it now: it isn’t shown again.',
			auditUrl: `${event.url.origin}/audit/${data.token}`
		};
	},
	revokeAuditLink: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/audit-links/{id}/revoke',
			{ params: { path: { id: formString(form, 'linkId') } } }
		);
		if (!response.ok) return failed(response.status, problem, 'Could not turn it off.');
		return { message: 'Turned off.' };
	},
	startAssessment: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/programs/{id}/assessments', {
			params: { path: { id: event.params.id } },
			body: {
				versionId: formString(form, 'versionId'),
				name: formString(form, 'name'),
				kind: formString(form, 'kind') as components['schemas']['AssessmentKind'],
				assessorName: formString(form, 'assessorName') || null
			}
		});
		if (!data) return failed(response.status, problem, 'Could not start it.');
		redirect(303, `/compliance/assessments/${data.id}`);
	},
	saveFinding: async (event) => {
		const form = await event.request.formData();
		const id = formString(form, 'findingId');
		const dues = form.getAll('milestoneDue').map((v) => (typeof v === 'string' ? v : ''));
		const milestones = form
			.getAll('milestone')
			.map(String)
			.map((t, i) => ({
				title: t.trim(),
				dueOn: dues[i] || null,
				done: form.getAll('milestoneDone').map(String).includes(String(i))
			}))
			.filter((m) => m.title);
		const body = {
			title: formString(form, 'title'),
			description: formString(form, 'description') || null,
			severity: formString(form, 'severity') as components['schemas']['FindingSeverity'],
			status: formString(form, 'status') as components['schemas']['FindingStatus'],
			dueOn: formString(form, 'dueOn') || null,
			ownerId: formString(form, 'ownerId') || null,
			resolution: formString(form, 'resolution') || null,
			milestones,
			version: id ? Number(formString(form, 'version')) : null
		};
		const res = id
			? await api(event).PUT('/api/v1/grc/findings/{id}', { params: { path: { id } }, body })
			: await api(event).POST('/api/v1/grc/programs/{id}/findings', {
					params: { path: { id: event.params.id } },
					body
				});
		if (!res.response.ok) return failed(res.response.status, res.error, 'Could not save it.');
		return { message: 'Saved.' };
	},
	raiseRisk: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/grc/findings/{id}/risk', {
			params: { path: { id: formString(form, 'findingId') } }
		});
		if (!data) return failed(response.status, problem, 'Could not raise it.');
		redirect(303, `/compliance/risks/${data.riskId}`);
	},
	requestEvidence: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/programs/{id}/evidence-requests',
			{
				params: { path: { id: event.params.id } },
				body: {
					controlId: formString(form, 'controlId'),
					title: formString(form, 'title'),
					instructions: formString(form, 'instructions') || null,
					contactId: formString(form, 'contactId') || null,
					dueOn: formString(form, 'dueOn') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not ask.');
		return { message: 'Asked. The client sees it in their portal.' };
	},
	decideRequest: async (event) => {
		const form = await event.request.formData();
		const decision = formString(form, 'decision');
		const { error: problem, response } = await api(event).POST(
			'/api/v1/grc/evidence-requests/{id}/decision',
			{
				params: { path: { id: formString(form, 'requestId') } },
				body: {
					decision: decision === 'accept' ? 'accept' : decision === 'return' ? 'return' : 'cancel',
					note: formString(form, 'note') || null,
					validUntil: formString(form, 'validUntil') || null
				}
			}
		);
		if (!response.ok) return failed(response.status, problem, 'Could not do that.');
		return {
			message:
				decision === 'accept'
					? 'Kept as evidence.'
					: decision === 'return'
						? 'Sent back to the client.'
						: 'Cancelled.'
		};
	},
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

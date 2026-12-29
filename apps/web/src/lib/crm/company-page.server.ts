import { error, fail, redirect } from '@sveltejs/kit';
import { isApiProblem } from '@usehuxley/api-client';
import { hoursFromForm } from '#lib/crm/hours.ts';
import { companyViewKey, type CompanyView } from '#lib/crm/view.ts';
import { actionsFor } from '#lib/forms/actions.server.ts';
import { formString } from '#lib/forms.ts';
import { api, apiHeaders, apiUrl } from '#lib/server/api.ts';
import {
	loadRecordPdfs,
	PDF_RECORDS,
	recordPdfActions,
	type PdfRecord
} from '#lib/server/recordPdf.ts';
import { problemMessage } from '#lib/server/problems.ts';
import type { components } from '@usehuxley/api-client';
import type { Actions, RequestEvent, ServerLoadEvent } from '@sveltejs/kit';

type AgreementInput = components['schemas']['AgreementInput'];
type Organization = components['schemas']['Organization'];

/** A client's or a provider's page: the same page, with what fits each. */
export type CompanyKind = 'client' | 'provider';

/** The page's address for an organization of `kind`. */
export const companyHref = (kind: CompanyKind, id: string) =>
	`/${kind === 'client' ? 'clients' : 'providers'}/${id}`;

type Parent = { user: components['schemas']['MeView'] };

/** The clients list, or the providers list. */
export async function loadCompanies(
	event: ServerLoadEvent<Partial<Record<string, string>>, Parent>,
	kind: CompanyKind
) {
	const search = event.url.searchParams.get('q') ?? '';
	const client = api(event);
	const { user } = await event.parent();
	// Adding one makes an organization: `org:create` where it goes (the API
	// checks it there too).
	const canCreate = user.grantedPermissions.includes('org:create');
	const [list, orgs, view, maps] = await Promise.all([
		client.GET('/api/v1/companies', { params: { query: { search: search || undefined, kind } } }),
		canCreate ? client.GET('/api/v1/orgs') : Promise.resolve({ data: undefined }),
		client.GET('/api/v1/me/ui-preferences/{key}', {
			params: { path: { key: companyViewKey(kind) } }
		}),
		// The all-clients map (sc-295) is there when maps are on.
		kind === 'client'
			? client.GET('/api/v1/maps').catch(() => ({ data: undefined }))
			: Promise.resolve({ data: undefined })
	]);
	if (list.response.status === 404) error(404, 'Clients and contacts are turned off.');
	if (!list.data) error(503, `Could not load ${kind}s.`);
	// List or cards: kept for you on the server (sc-260). List by default.
	const shown: CompanyView = view.data?.value === 'cards' ? 'cards' : 'list';
	return {
		companies: list.data,
		search,
		parents: canCreate ? parentOptions(orgs.data ?? [], kind) : [],
		view: shown,
		mapsOn: maps.data?.enabled ?? false
	};
}

/**
 * Where a new client or provider can go, in tree order (the root first, so
 * it's the default): any active organization for a client; for a provider,
 * active providers only, since a provider can't sit under a client.
 */
export function parentOptions(orgs: Organization[], kind: CompanyKind) {
	return orgs
		.filter((o) => o.status === 'active' && (kind === 'client' || o.kind === 'provider'))
		.map((o) => ({
			value: o.id,
			label: `${'\u00a0\u00a0'.repeat(Math.max(0, o.depth - 1))}${o.name}`
		}));
}

/** Form action: adds a client or provider, then opens its page. */
export async function createCompany(event: RequestEvent, kind: CompanyKind) {
	const form = await event.request.formData();
	const {
		data,
		error: problem,
		response
	} = await api(event).POST('/api/v1/orgs', {
		body: { parentId: formString(form, 'parentId'), kind, name: formString(form, 'name') }
	});
	if (!data) {
		return fail(response.status, {
			create: { message: problemMessage(problem, `Could not add the ${kind}.`) }
		});
	}
	redirect(303, companyHref(kind, data.id));
}

export async function loadCompany(
	event: ServerLoadEvent<{ id: string }, Parent>,
	kind: CompanyKind
) {
	const client = api(event);
	const id = event.params.id;
	const search = event.url.searchParams.get('q') ?? '';
	const path = { params: { path: { id } } };
	const [org, company, sites, contacts, actions] = await Promise.all([
		client.GET('/api/v1/orgs/{id}', path),
		client.GET('/api/v1/orgs/{id}/company', path),
		client.GET('/api/v1/orgs/{id}/sites', path),
		client.GET('/api/v1/orgs/{id}/contacts', {
			params: { path: { id }, query: { search: search || undefined, limit: 200 } }
		}),
		kind === 'client' ? actionsFor(event, 'client', id) : Promise.resolve([])
	]);
	const noun = kind === 'client' ? 'client' : 'provider';
	if (org.response.status === 404 || company.response.status === 404) {
		error(404, `${noun === 'client' ? 'Client' : 'Provider'} not found.`);
	}
	if (!org.data || !company.data || !sites.data || !contacts.data) {
		error(503, `Could not load the ${noun}.`);
	}
	// Links to a client's page can lead to a provider (a ticket's
	// organization, say): send them to the page for its kind.
	if (org.data.kind !== kind) {
		redirect(307, `${companyHref(org.data.kind, id)}${event.url.search}`);
	}
	const isClient = kind === 'client';
	const { user } = await event.parent();
	const has = (module: string, permission: string) =>
		user.activeModules.includes(module) && user.grantedPermissions.includes(permission);
	// The portal and health are a client's; a provider has the rest, its own
	// agreements included (they apply to the clients below it too).
	const showAgreements = has('contracts', 'agreement:read');
	const [
		vault,
		documents,
		assets,
		agreements,
		workTypes,
		assetTypes,
		products,
		slaPolicies,
		programs
	] = await Promise.all([
		has('vault', 'vault:read') && !user.impersonation
			? client.GET('/api/v1/vault/items', { params: { query: { orgId: id } } })
			: Promise.resolve({ data: undefined }),
		has('knowledge', 'kb:read')
			? client.GET('/api/v1/kb/articles', { params: { query: { orgId: id, limit: 200 } } })
			: Promise.resolve({ data: undefined }),
		has('cmdb', 'asset:read')
			? client.GET('/api/v1/assets', { params: { query: { orgId: id, limit: 500 } } })
			: Promise.resolve({ data: undefined }),
		showAgreements
			? client.GET('/api/v1/agreements', { params: { query: { orgId: id } } })
			: Promise.resolve({ data: undefined }),
		showAgreements ? client.GET('/api/v1/work-types') : Promise.resolve({ data: undefined }),
		showAgreements && user.activeModules.includes('cmdb')
			? client.GET('/api/v1/asset-types')
			: Promise.resolve({ data: undefined }),
		showAgreements && user.grantedPermissions.includes('catalog:read')
			? client.GET('/api/v1/catalog/products', { params: { query: { active: true } } })
			: Promise.resolve({ data: undefined }),
		showAgreements && user.activeModules.includes('servicedesk')
			? client.GET('/api/v1/servicedesk/sla-policies')
			: Promise.resolve({ data: undefined }),
		has('grc', 'grc:read')
			? client.GET('/api/v1/grc/programs', { params: { query: { orgId: id } } })
			: Promise.resolve({ data: undefined })
	]);
	// Network discovery for a client (ADR-158): the MSP's opt-in, and
	// whether the client switched it off in the portal.
	const discoverySettings =
		isClient && has('cmdb', 'discovery:read')
			? await client
					.GET('/api/v1/discovery/settings/{org_id}', { params: { path: { org_id: id } } })
					.then((r) => r.data ?? null)
					.catch(() => null)
			: null;
	const discoveryProfiles = discoverySettings
		? ((
				await client
					.GET('/api/v1/discovery/profiles', { params: { query: { orgId: id } } })
					.catch(() => ({ data: undefined }))
			).data ?? [])
		: [];
	const showPortal = isClient && has('portal', 'crm:read');
	const health =
		isClient && has('cx', 'crm:read')
			? await client.GET('/api/v1/orgs/{id}/health', { params: { path: { id } } })
			: { data: undefined };
	const [portalAccounts, portalProviders, users] = await Promise.all([
		showPortal
			? client.GET('/api/v1/orgs/{id}/portal-accounts', { params: { path: { id } } })
			: Promise.resolve({ data: undefined }),
		showPortal
			? client.GET('/api/v1/orgs/{id}/portal-identity-providers', { params: { path: { id } } })
			: Promise.resolve({ data: undefined }),
		// A provider's users: whoever holds a role there.
		!isClient && user.grantedPermissions.includes('user:read')
			? client.GET('/api/v1/orgs/{id}/role-assignments', { params: { path: { id } } })
			: Promise.resolve({ data: undefined })
	]);
	const accountTeam = isClient ? await loadAccountTeam(event, id) : null;
	// How site maps are drawn (Settings → Maps); none when maps are off.
	const mapView = await client
		.GET('/api/v1/maps')
		.then((r) => (r.data?.enabled ? r.data : null))
		.catch(() => null);
	// The client page's widgets (ADR-134), limited to this client.
	const widgets =
		isClient && user.grantedPermissions.includes('dashboard:read')
			? ((
					await client
						.GET('/api/v1/widget-layouts/{place}/view', {
							params: { path: { place: 'company' }, query: { orgId: id } }
						})
						.catch(() => ({ data: undefined }))
				).data?.cells ?? [])
			: [];
	// A client's own PDF templates for each record kind (sc-285, sc-302),
	// for those who may manage reports at this client.
	const pdfKinds = isClient
		? (Object.keys(PDF_RECORDS) as PdfRecord[]).filter((record) =>
				has(PDF_RECORDS[record].module, 'report:manage')
			)
		: [];
	const allOrgs = pdfKinds.length > 0 ? ((await client.GET('/api/v1/orgs')).data ?? []) : [];
	const pdfs = (
		(pdfKinds.length > 0
			? await loadRecordPdfs(event, pdfKinds, allOrgs, user.grantedPermissions, id)
			: null) ?? []
	).filter((p) => p.orgs.some((o) => o.canManage));
	// This month's usage of each active agreement.
	const usage = Object.fromEntries(
		await Promise.all(
			(agreements.data ?? [])
				.filter((a) => a.status === 'active')
				.map(async (a) => {
					const { data } = await client.GET('/api/v1/agreements/{id}/usage', {
						params: { path: { id: a.id } }
					});
					return [a.id, data ?? null] as const;
				})
		)
	);
	return {
		kind,
		org: org.data,
		users: users.data ?? null,
		accountTeam,
		company: company.data,
		sites: sites.data,
		map: mapView,
		contacts: contacts.data,
		actions,
		vault: vault.data ?? null,
		// The vault is closed while impersonating (ADR-144): the tab says so.
		vaultBlocked: has('vault', 'vault:read') && Boolean(user.impersonation),
		programs: programs.data ?? null,
		documents: documents.data?.items ?? null,
		assets: assets.data?.items ?? null,
		discovery: discoverySettings
			? {
					settings: discoverySettings,
					profiles: discoveryProfiles.length,
					canManage: user.grantedPermissions.includes('discovery:manage')
				}
			: null,
		portal: showPortal
			? {
					accounts: portalAccounts.data ?? [],
					providers: portalProviders.data ?? [],
					canManage: user.grantedPermissions.includes('crm:manage')
				}
			: null,
		agreements: agreements.data ?? null,
		health: health.data ?? null,
		widgets,
		agreementUsage: usage,
		workTypes: workTypes.data ?? [],
		assetTypes: (assetTypes.data ?? []).filter((t) => !t.archived),
		products: (products.data ?? []).filter((p) => p.kind !== 'bundle'),
		slaPolicies: (slaPolicies.data ?? []).map((p) => ({ id: p.id, name: p.name })),
		canManageAgreements: user.grantedPermissions.includes('agreement:manage'),
		canSignAgreements:
			user.activeModules.includes('signing') && user.grantedPermissions.includes('sign:send'),
		canWriteAssets: user.grantedPermissions.includes('asset:write'),
		canWriteDocs: user.grantedPermissions.includes('kb:write'),
		canManageVault: user.grantedPermissions.includes('vault:manage'),
		// Vault items sent as secret links (sc-319).
		vaultSecretLinks:
			vault.data && has('secret_links', 'secret_link:create') && has('vault', 'vault:reveal')
				? ((await client.GET('/api/v1/secret-links/settings')).data ?? null)
				: null,
		pdfs,
		search,
		tab: event.url.searchParams.get('tab') ?? 'overview'
	};
}

/**
 * A client's account team, the roles, and the people who can be added
 * (with `user:read`; without it the team is shown but not added to).
 */
async function loadAccountTeam(event: ServerLoadEvent<{ id: string }, Parent>, id: string) {
	const client = api(event);
	const { user } = await event.parent();
	const [members, roles, people] = await Promise.all([
		client.GET('/api/v1/orgs/{id}/account-team', { params: { path: { id } } }),
		client.GET('/api/v1/account-team-roles'),
		user.grantedPermissions.includes('user:read')
			? client.GET('/api/v1/users', { params: { query: { limit: 200, kind: 'human' } } })
			: Promise.resolve({ data: undefined })
	]);
	if (!members.data) return null;
	return {
		members: members.data,
		roles: (roles.data ?? []).map((r) => ({ value: r.id, label: r.name })),
		people: (people.data?.items ?? [])
			.filter((u) => u.status === 'active')
			.map((u) => ({ value: u.id, label: u.displayName })),
		canManage: user.grantedPermissions.includes('crm:manage')
	};
}

/** Field errors from a problem, keyed by field name. */
function fieldErrors(problem: unknown): Record<string, string> {
	const errors: Record<string, string> = {};
	if (isApiProblem(problem)) {
		for (const e of problem.errors ?? []) errors[e.pointer.replace(/^\//, '')] = e.message;
	}
	return errors;
}

/** A site from the site form: address, timezone and one range a day. */
function siteBody(form: FormData) {
	const hours = hoursFromForm(form);
	const version = formString(form, 'version');
	return {
		name: formString(form, 'name'),
		addressLine1: formString(form, 'addressLine1') || null,
		addressLine2: formString(form, 'addressLine2') || null,
		city: formString(form, 'city') || null,
		region: formString(form, 'region') || null,
		postalCode: formString(form, 'postalCode') || null,
		country: formString(form, 'country') || null,
		timezone: formString(form, 'timezone') || null,
		phone: formString(form, 'phone') || null,
		isPrimary: form.get('isPrimary') === 'on',
		hours,
		...siteLocation(form),
		...(version ? { version: Number(version) } : {})
	};
}

/** The site form's location: from the address, or by hand. Left out when
 * the form has no location fields (maps are off). */
function siteLocation(form: FormData) {
	const source = formString(form, 'locationSource');
	if (source === 'address') return { locationSource: 'address' as const };
	if (source !== 'manual') return {};
	const number = (name: string) => {
		const text = formString(form, name).trim();
		const value = text === '' ? NaN : Number(text);
		return Number.isFinite(value) ? value : null;
	};
	return {
		locationSource: 'manual' as const,
		latitude: number('latitude'),
		longitude: number('longitude')
	};
}

/** A vault item from its form. The secret is sent only when typed. */
/** An SNMP item's settings and community or keys from the vault dialog. */
function snmpBody(form: FormData) {
	const value = (name: string) => formString(form, name) || undefined;
	return {
		version: formString(form, 'snmpVersion') || 'v3',
		securityLevel: value('snmpLevel'),
		authProtocol: value('snmpAuthProtocol'),
		privProtocol: value('snmpPrivProtocol'),
		context: value('snmpContext'),
		community: value('snmpCommunity'),
		authKey: value('snmpAuthKey'),
		privKey: value('snmpPrivKey')
	};
}

function vaultBody(form: FormData) {
	const kind = formString(form, 'kind') || 'login';
	if (kind === 'snmp') {
		return {
			name: formString(form, 'name'),
			kind,
			username: formString(form, 'username'),
			url: formString(form, 'url'),
			notes: formString(form, 'notes'),
			tags: formString(form, 'tags')
				.split(',')
				.map((t) => t.trim())
				.filter(Boolean),
			snmp: snmpBody(form)
		};
	}
	const secret = formString(form, 'secret');
	return {
		name: formString(form, 'name'),
		kind,
		username: formString(form, 'username'),
		url: formString(form, 'url'),
		notes: formString(form, 'notes'),
		tags: formString(form, 'tags')
			.split(',')
			.map((t) => t.trim())
			.filter(Boolean),
		...(secret ? { secret } : {})
	};
}

type ProviderInput = components['schemas']['PortalIdentityProviderInput'];

export const companyActions = {
	...recordPdfActions,
	discovery: async (event) => {
		const form = await event.request.formData();
		const enabled = formString(form, 'enabled') === 'on';
		const {
			data,
			error: problem,
			response
		} = await api(event).PUT('/api/v1/discovery/settings/{org_id}', {
			params: { path: { org_id: event.params.id } },
			body: { enabled }
		});
		if (!data)
			return fail(response.status, {
				discovery: { message: problemMessage(problem, 'Could not change network discovery.') }
			});
		return {
			discovery: {
				done: data.enabled
					? 'Network discovery is on for this client.'
					: 'Network discovery is off for this client.'
			}
		};
	},
	teamAdd: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).POST('/api/v1/orgs/{id}/account-team', {
			params: { path: { id: event.params.id } },
			body: { userId: formString(form, 'userId'), roleId: formString(form, 'roleId') }
		});
		if (response.status !== 201) {
			return fail(response.status, {
				team: { message: problemMessage(problem, 'Could not add them to the team.') }
			});
		}
		return { team: { done: 'Added to the account team.' } };
	},
	teamRemove: async (event) => {
		const memberId = formString(await event.request.formData(), 'memberId');
		const { error: problem, response } = await api(event).DELETE('/api/v1/account-team/{id}', {
			params: { path: { id: memberId } }
		});
		if (response.status !== 204) {
			return fail(response.status, {
				team: { message: problemMessage(problem, 'Could not take them off the team.') }
			});
		}
		return { team: { done: 'Taken off the account team.' } };
	},
	providerSave: async (event) => {
		const form = await event.request.formData();
		const providerId = formString(form, 'providerId');
		let body: ProviderInput;
		try {
			body = JSON.parse(formString(form, 'provider')) as ProviderInput;
		} catch {
			return fail(400, { portal: { message: 'The provider could not be read.' } });
		}
		const result = providerId
			? await api(event).PUT('/api/v1/portal-identity-providers/{id}', {
					params: { path: { id: providerId } },
					body
				})
			: await api(event).POST('/api/v1/orgs/{id}/portal-identity-providers', {
					params: { path: { id: event.params.id } },
					body
				});
		if (!result.data) {
			return fail(result.response.status, {
				portal: { message: problemMessage(result.error, 'Could not save the provider.') }
			});
		}
		return { portal: { done: 'Sign-in provider saved.' } };
	},
	providerDelete: async (event) => {
		const providerId = formString(await event.request.formData(), 'providerId');
		const { error: problem, response } = await api(event).DELETE(
			'/api/v1/portal-identity-providers/{id}',
			{ params: { path: { id: providerId } } }
		);
		if (response.status !== 204) {
			return fail(response.status, {
				portal: { message: problemMessage(problem, 'Could not delete it.') }
			});
		}
		return { portal: { done: 'Sign-in provider deleted.' } };
	},
	agreementSave: async (event) => {
		const form = await event.request.formData();
		const agreementId = formString(form, 'agreementId');
		let body: AgreementInput;
		try {
			body = JSON.parse(formString(form, 'agreement')) as AgreementInput;
		} catch {
			return fail(400, { agreement: { errors: {}, message: 'The agreement could not be read.' } });
		}
		const result = agreementId
			? await api(event).PUT('/api/v1/agreements/{id}', {
					params: { path: { id: agreementId } },
					body
				})
			: await api(event).POST('/api/v1/agreements', {
					body: { orgId: event.params.id, agreement: body }
				});
		if (!result.data) {
			return fail(result.response.status, {
				agreement: {
					errors: fieldErrors(result.error),
					message: problemMessage(result.error, 'Could not save the agreement.')
				}
			});
		}
		return { agreement: { saved: agreementId ? 'Agreement saved.' : 'Agreement added.' } };
	},
	agreementSign: async (event) => {
		const agreementId = formString(await event.request.formData(), 'agreementId');
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/sign/from-agreement/{id}', {
			params: { path: { id: agreementId } }
		});
		if (!data) {
			return fail(response.status, {
				agreement: {
					errors: {},
					message: problemMessage(problem, 'Could not start an envelope.')
				}
			});
		}
		redirect(303, `/signing/${data.id}`);
	},
	agreementDelete: async (event) => {
		const agreementId = formString(await event.request.formData(), 'agreementId');
		const { error: problem, response } = await api(event).DELETE('/api/v1/agreements/{id}', {
			params: { path: { id: agreementId } }
		});
		if (response.status !== 204) {
			return fail(response.status, {
				agreement: { errors: {}, message: problemMessage(problem, 'Could not delete it.') }
			});
		}
		return { agreement: { saved: 'Agreement deleted.' } };
	},
	vaultSave: async (event) => {
		const form = await event.request.formData();
		const itemId = formString(form, 'itemId');
		const body = vaultBody(form);
		const result = itemId
			? await api(event).PATCH('/api/v1/vault/items/{id}', {
					params: { path: { id: itemId } },
					body: {
						version: Number(formString(form, 'version')),
						...body,
						clearSecret: form.get('clearSecret') === 'on',
						clearFile: form.get('clearFile') === 'on'
					}
				})
			: await api(event).POST('/api/v1/vault/items', { body: { orgId: event.params.id, ...body } });
		if (!result.data) {
			return fail(result.response.status, {
				vault: {
					errors: fieldErrors(result.error),
					message: problemMessage(result.error, 'Could not save it.')
				}
			});
		}
		// A file chosen in the dialog (sc-359): sealed onto the item by the API.
		const file = form.get('file');
		if (file instanceof File && file.size > 0) {
			const upload = new FormData();
			upload.append('file', file, file.name);
			const res = await fetch(
				`${apiUrl}/api/v1/vault/items/${encodeURIComponent(result.data.id)}/file`,
				{ method: 'POST', headers: apiHeaders(event), body: upload }
			);
			if (!res.ok) {
				const problem: unknown = await res.json().catch(() => null);
				return fail(res.status, {
					vault: {
						errors: fieldErrors(problem),
						message: problemMessage(
							problem,
							itemId
								? 'Saved, but the file could not be kept.'
								: 'Added, but the file could not be kept.'
						)
					}
				});
			}
		}
		return { vault: { saved: true } };
	},
	vaultDelete: async (event) => {
		const itemId = formString(await event.request.formData(), 'itemId');
		const { error: problem, response } = await api(event).DELETE('/api/v1/vault/items/{id}', {
			params: { path: { id: itemId } }
		});
		if (response.status !== 204) {
			return fail(response.status, {
				vault: { message: problemMessage(problem, 'Could not delete it.') }
			});
		}
		return { vault: { saved: true } };
	},
	company: async (event) => {
		const form = await event.request.formData();
		const { error: problem, response } = await api(event).PUT('/api/v1/orgs/{id}/company', {
			params: { path: { id: event.params.id } },
			body: {
				relationship: formString(form, 'relationship'),
				status: formString(form, 'status'),
				website: formString(form, 'website') || null,
				phone: formString(form, 'phone') || null,
				notes: formString(form, 'notes') || null,
				directionsUrl: formString(form, 'directionsUrl').trim() || null,
				version: Number(formString(form, 'version'))
			}
		});
		if (response.status !== 200) {
			return fail(response.status, {
				company: {
					errors: fieldErrors(problem),
					message: problemMessage(problem, 'Could not save the details.')
				}
			});
		}
		return { company: { saved: true } };
	},
	site: async (event) => {
		const form = await event.request.formData();
		const siteId = formString(form, 'id');
		const body = siteBody(form);
		const { error: problem, response } = siteId
			? await api(event).PUT('/api/v1/sites/{id}', {
					params: { path: { id: siteId } },
					body
				})
			: await api(event).POST('/api/v1/orgs/{id}/sites', {
					params: { path: { id: event.params.id } },
					body
				});
		if (response.status !== 200 && response.status !== 201) {
			return fail(response.status, {
				site: {
					errors: fieldErrors(problem),
					message: problemMessage(problem, 'Could not save the site.')
				}
			});
		}
		return { site: { saved: true } };
	},
	archiveSite: async (event) => {
		const id = formString(await event.request.formData(), 'id');
		const { error: problem, response } = await api(event).DELETE('/api/v1/sites/{id}', {
			params: { path: { id } }
		});
		if (response.status !== 204) {
			return fail(response.status, {
				site: { errors: {}, message: problemMessage(problem, 'Could not archive the site.') }
			});
		}
		return { site: { archived: true } };
	},
	contact: async (event) => {
		const form = await event.request.formData();
		const {
			data,
			error: problem,
			response
		} = await api(event).POST('/api/v1/orgs/{id}/contacts', {
			params: { path: { id: event.params.id } },
			body: {
				firstName: formString(form, 'firstName'),
				lastName: formString(form, 'lastName'),
				email: formString(form, 'email') || null,
				phone: formString(form, 'phone') || null,
				jobTitle: formString(form, 'jobTitle') || null
			}
		});
		if (!data) {
			return fail(response.status, {
				contact: {
					errors: fieldErrors(problem),
					message: problemMessage(problem, 'Could not add the contact.')
				}
			});
		}
		redirect(303, `/contacts/${data.id}`);
	}
} satisfies Actions<{ id: string }>;

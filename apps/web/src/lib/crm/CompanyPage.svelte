<!-- A client's or a provider's page (the clients and providers routes share
     it): company details, contacts, sites and the modules' records. -->
<script lang="ts">
	import RecordPdfCard from '#lib/reports/RecordPdfCard.svelte';
	import NotWhileImpersonating from '#lib/impersonation/NotWhileImpersonating.svelte';
	import PageTitle from '#lib/PageTitle.svelte';
	import ActionsCard from '#lib/forms/ActionsCard.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import {
		Globe,
		Map as MapIcon,
		Navigation,
		MapPin,
		Phone,
		Plus,
		Search,
		Sparkles,
		UserPlus
	} from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		Dialog,
		Field,
		Input,
		Select,
		Switch,
		Tabs,
		toast,
		tray
	} from '@usehuxley/ui';
	import VaultPanel from '#lib/vault/VaultPanel.svelte';
	import { WidgetGrid } from '@usehuxley/widgets';
	import AgreementsPanel from '#lib/agreements/AgreementsPanel.svelte';
	import PortalPanel from '#lib/portal/PortalPanel.svelte';
	import AccountTeamCard from '#lib/crm/AccountTeamCard.svelte';
	import HealthCard from '#lib/crm/HealthCard.svelte';
	import SiteForm from '#lib/crm/SiteForm.svelte';
	import { SiteMap, directionsHref } from '@usehuxley/maps';
	import { located, locationNote } from '#lib/maps/map.ts';
	import { RELATIONSHIPS, STATUSES, hoursSummary, label, statusTone } from '#lib/crm/labels.ts';
	import type { PageProps } from '../../routes/(app)/clients/[id]/$types';

	let { data, form }: Pick<PageProps, 'data' | 'form'> = $props();

	// The portal, health and actions are a client's; a provider has its users
	// instead. Both have agreements.
	let isClient = $derived(data.kind === 'client');
	let noun = $derived(isClient ? 'Client' : 'Provider');
	let listHref = $derived(isClient ? resolve('/(app)/clients') : resolve('/(app)/providers'));

	let canManage = $derived(data.user.grantedPermissions.includes('crm:manage'));
	// The tab from the address, at first; then wherever you go.
	const initialTab = () => data.tab;
	let tab = $state(initialTab());
	let company = $derived(data.company);

	$effect(() => {
		tray.open({
			key: `client:${data.org.id}`,
			kind: 'client',
			href: `${listHref}/${data.org.id}`,
			title: data.org.name,
			subtitle: noun,
			color: tileColor(data.org.name)
		});
	});
	let primarySite = $derived(data.sites.find((s) => s.isPrimary) ?? null);

	let relationship = $state('');
	let status = $state('');
	$effect(() => {
		relationship = data.company.relationship;
		status = data.company.status;
	});

	let addingContact = $state(false);
	/** The site being edited ('new' for a new one), in a dialog. */
	let editing = $state<string | null>(null);
	let siteOpen = $state(false);
	const editSite = (id: string) => {
		editing = id;
		siteOpen = true;
	};
	let editingSite = $derived(data.sites.find((s) => s.id === editing) ?? null);

	/** The site whose map is open, in a dialog. */
	let mapSiteId = $state<string | null>(null);
	let mapOpen = $state(false);
	const showMap = (id: string) => {
		mapSiteId = id;
		mapOpen = true;
	};
	let mapSite = $derived(data.sites.find((s) => s.id === mapSiteId) ?? null);
	/** A located site's directions link: the client's own, or the one in
	 *  Settings → Maps (sc-308). */
	const directions = (site: (typeof data.sites)[number]) =>
		data.map && located(site)
			? directionsHref(
					{ directionsUrl: company.directionsUrl || data.map.directionsUrl },
					site.latitude!,
					site.longitude!
				)
			: null;
	const addressLines = (site: (typeof data.sites)[number]) =>
		[
			site.addressLine1,
			site.addressLine2,
			[site.postalCode, site.city].filter(Boolean).join(' '),
			[site.region, site.country].filter(Boolean).join(', ')
		]
			.filter(Boolean)
			.join('\n');

	const companyErrors = $derived(
		form && 'company' in form && form.company && 'errors' in form.company
			? (form.company.errors ?? {})
			: {}
	);
	const siteErrors = $derived(
		form && 'site' in form && form.site && 'errors' in form.site ? (form.site.errors ?? {}) : {}
	);
	const contactErrors = $derived(
		form && 'contact' in form && form.contact && 'errors' in form.contact
			? (form.contact.errors ?? {})
			: {}
	);

	// A steady colour per organization, for its initial: dark enough for white text.
	const TILES = ['#0f7c8a', '#5a4fb5', '#b4561e', '#2d6a3e', '#8a2f5b', '#2f6db3', '#6b5a1e'];
	function tileColor(name: string) {
		let h = 0;
		for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
		return TILES[h % TILES.length];
	}

	const saved =
		(done: string, close?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: done, tone: 'success' });
				close?.();
			} else if (result.type === 'failure') {
				const data = result.data as Record<string, { message?: string }> | undefined;
				const message = Object.values(data ?? {})[0]?.message;
				if (message) toast.push({ title: message, tone: 'danger' });
			}
		};
</script>

<PageTitle title={`${data.org.name} · ${noun}s`} />

<div class="flex flex-col gap-6">
	<div>
		<a href={listHref} class="text-sm text-fg-muted hover:text-fg">← {noun}s</a>
		<div class="mt-3 flex flex-wrap items-center gap-3">
			<span
				class="grid size-12 flex-none place-items-center rounded-xl text-xl font-extrabold text-white"
				style="background:{tileColor(data.org.name)}"
				aria-hidden="true"
			>
				{data.org.name.trim().charAt(0).toUpperCase()}
			</span>
			<h1 class="text-[26px] font-extrabold tracking-tight text-fg">{data.org.name}</h1>
			<Badge tone={statusTone(company.status)}>{label(STATUSES, company.status)}</Badge>
			{#if isClient}
				<Badge>{label(RELATIONSHIPS, company.relationship)}</Badge>
			{/if}
			{#if isClient && data.user.grantedPermissions.includes('ai:use')}
				<Button href="{resolve('/(app)/assistant')}?client={data.org.id}" variant="ghost">
					<Sparkles size={16} /> Ask the Assistant
				</Button>
			{/if}
		</div>
		<p class="mt-2 flex flex-wrap gap-x-5 gap-y-1 text-sm text-fg-muted">
			{#if company.website}
				<span class="flex items-center gap-1.5"><Globe size={14} /> {company.website}</span>
			{/if}
			{#if company.phone}
				<span class="flex items-center gap-1.5"><Phone size={14} /> {company.phone}</span>
			{/if}
			{#if primarySite}
				<span class="flex items-center gap-1.5">
					<MapPin size={14} />
					{[primarySite.name, primarySite.city, primarySite.country].filter(Boolean).join(', ')}
				</span>
			{/if}
		</p>
	</div>

	<Tabs
		bind:value={tab}
		label="{noun} sections"
		items={[
			{ value: 'overview', label: 'Overview' },
			{ value: 'contacts', label: `Contacts (${data.contacts.total})` },
			{ value: 'sites', label: `Sites (${data.sites.length})` },
			...(data.users ? [{ value: 'users', label: `Users (${data.users.length})` }] : []),
			...(data.assets ? [{ value: 'assets', label: `Assets (${data.assets.length})` }] : []),
			...(data.documents
				? [{ value: 'documentation', label: `Documentation (${data.documents.length})` }]
				: []),
			...(data.vault ? [{ value: 'vault', label: `Passwords (${data.vault.length})` }] : []),
			...(data.vaultBlocked ? [{ value: 'vault', label: 'Passwords' }] : []),
			...(data.agreements
				? [{ value: 'agreements', label: `Agreements (${data.agreements.length})` }]
				: []),
			...(data.programs
				? [{ value: 'compliance', label: `Compliance (${data.programs.length})` }]
				: []),
			...(data.portal ? [{ value: 'portal', label: 'Portal' }] : []),
			...(data.pdfs.length > 0 ? [{ value: 'templates', label: 'PDF Templates' }] : [])
		]}
	>
		{#snippet panel(value)}
			{#if value === 'overview'}
				{#if data.widgets.length > 0}
					<WidgetGrid cells={data.widgets} label="Client widgets" />
				{/if}
				{#if isClient && data.user.grantedPermissions.includes('dashboard:manage')}
					<p class="text-right text-[12.5px]">
						<a
							href="{resolve('/(app)/widget-layouts/[place]', {
								place: 'company'
							})}?org={data.org.id}"
							class="font-semibold text-accent hover:underline"
						>
							{data.widgets.length > 0 ? 'Edit Client Widgets' : 'Add Widgets to Client Pages'}
						</a>
					</p>
				{/if}
				{#if data.health}<HealthCard health={data.health} />{/if}
				<ActionsCard actions={data.actions} orgId={data.org.id} />
				{#if data.map && primarySite}
					<Card title="Primary Office" description={primarySite.name}>
						<div class="flex flex-col gap-3">
							{#if located(primarySite)}
								<SiteMap
									map={data.map}
									latitude={primarySite.latitude}
									longitude={primarySite.longitude}
									label={primarySite.name}
								/>
							{:else}
								<p class="text-sm text-fg-muted">{locationNote(primarySite, data.map)}</p>
							{/if}
							<p class="text-sm whitespace-pre-line text-fg-muted">
								{addressLines(primarySite) || 'No address'}
							</p>
							{#if directions(primarySite)}
								<div>
									<Button
										size="sm"
										href={directions(primarySite)!}
										target="_blank"
										rel="noopener noreferrer"
									>
										<Navigation size={14} /> Directions
									</Button>
								</div>
							{/if}
						</div>
					</Card>
				{/if}
				<Card title="Company Details">
					<form
						method="POST"
						action="?/company"
						class="grid gap-4 sm:grid-cols-2"
						use:enhance={saved('Details saved.')}
					>
						<input type="hidden" name="version" value={company.version} />
						<Field label="Status" for="status">
							<Select
								id="status"
								name="status"
								bind:value={status}
								options={STATUSES}
								disabled={!canManage}
							/>
						</Field>
						{#if isClient}
							<Field label="Relationship" for="relationship">
								<Select
									id="relationship"
									name="relationship"
									bind:value={relationship}
									options={RELATIONSHIPS}
									disabled={!canManage}
								/>
							</Field>
						{:else}
							<!-- A provider isn't a client, prospect, vendor or partner of
							     anyone: keep whatever is stored so the save doesn't fail. -->
							<input type="hidden" name="relationship" value={relationship} />
						{/if}
						<Field label="Website" for="website" error={companyErrors.website}>
							<Input
								id="website"
								name="website"
								type="url"
								value={company.website ?? ''}
								placeholder="https://"
								disabled={!canManage}
							/>
						</Field>
						<Field label="Phone" for="company-phone" error={companyErrors.phone}>
							<Input
								id="company-phone"
								name="phone"
								type="tel"
								value={company.phone ?? ''}
								disabled={!canManage}
							/>
						</Field>
						{#if data.map}
							<div class="sm:col-span-2">
								<Field
									label="Directions Link"
									for="company-directions"
									error={companyErrors.directionsUrl}
									hint="For a client that uses another maps app. Use {'{lat}'} and {'{lon}'} for the site's place. Leave it empty to use the link in Settings → Maps."
								>
									<Input
										id="company-directions"
										name="directionsUrl"
										type="url"
										maxlength={500}
										value={company.directionsUrl ?? ''}
										placeholder={data.map.directionsUrl ?? 'https://'}
										disabled={!canManage}
									/>
								</Field>
							</div>
						{:else}
							<input type="hidden" name="directionsUrl" value={company.directionsUrl ?? ''} />
						{/if}
						<div class="sm:col-span-2">
							<Field label="Notes" for="notes" error={companyErrors.notes}>
								<textarea
									id="notes"
									name="notes"
									rows={4}
									maxlength={10000}
									disabled={!canManage}
									class="rounded-control border border-border-strong bg-surface p-2 text-sm text-fg"
									>{company.notes ?? ''}</textarea
								>
							</Field>
						</div>
						{#if canManage}
							<div><Button type="submit" variant="primary">Save Details</Button></div>
						{/if}
					</form>
				</Card>
				{#if data.accountTeam}<AccountTeamCard {...data.accountTeam} />{/if}
			{:else if value === 'contacts'}
				<div class="flex flex-col gap-4">
					<div class="flex flex-wrap items-center justify-between gap-3">
						<form method="GET" class="flex gap-2" role="search">
							<input type="hidden" name="tab" value="contacts" />
							<label for="contact-search" class="sr-only">Search contacts</label>
							<Input
								id="contact-search"
								name="q"
								value={data.search}
								placeholder="Name or email"
								class="w-64"
							/>
							<Button type="submit"><Search size={16} /> Search</Button>
						</form>
						{#if canManage}
							<Button variant="primary" onclick={() => (addingContact = true)}>
								<UserPlus size={16} /> Add Contact
							</Button>
						{/if}
					</div>
					{#if data.contacts.items.length === 0}
						<p class="text-sm text-fg-muted">
							{data.search ? 'No contacts match.' : 'No contacts yet.'}
						</p>
					{:else}
						<div class="overflow-x-auto rounded-card border border-border bg-surface">
							<table class="w-full text-left text-sm" aria-label="Contacts">
								<thead
									class="border-b border-border bg-surface-sunken text-xs tracking-wide text-fg-muted uppercase"
								>
									<tr>
										<th scope="col" class="px-4 py-2.5 font-medium">Name</th>
										<th scope="col" class="px-4 py-2.5 font-medium">Job title</th>
										<th scope="col" class="px-4 py-2.5 font-medium">Email</th>
										<th scope="col" class="px-4 py-2.5 font-medium">Phone</th>
									</tr>
								</thead>
								<tbody>
									{#each data.contacts.items as contact (contact.id)}
										{@const here = contact.companies.find((c) => c.orgId === data.org.id)}
										<tr class="border-b border-border last:border-0 hover:bg-surface-sunken">
											<td class="px-4 py-2.5 font-medium">
												<a
													class="text-fg hover:text-accent"
													href={resolve('/(app)/contacts/[id]', { id: contact.id })}
												>
													{contact.name}
												</a>
												{#if here && !here.isPrimary}
													<Badge>Also at {contact.companies[0]?.orgName}</Badge>
												{/if}
											</td>
											<td class="px-4 py-2.5 text-fg-muted">{here?.jobTitle ?? ''}</td>
											<td class="px-4 py-2.5 text-fg-muted">{contact.email ?? ''}</td>
											<td class="px-4 py-2.5 text-fg-muted">
												{contact.phone ?? contact.mobile ?? ''}
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}
				</div>
			{:else if value === 'sites'}
				<div class="flex flex-col gap-4">
					{#if canManage}
						<div>
							<Button variant="primary" onclick={() => editSite('new')}>
								<Plus size={16} /> Add Site
							</Button>
						</div>
					{/if}
					{#if data.sites.length === 0}
						<p class="text-sm text-fg-muted">No sites yet.</p>
					{:else}
						<ul class="grid gap-3 sm:grid-cols-2" aria-label="Sites">
							{#each data.sites as site (site.id)}
								<li class="flex flex-col gap-2 rounded-card border border-border bg-surface p-4">
									<div class="flex items-start justify-between gap-2">
										<p class="font-medium text-fg">{site.name}</p>
										{#if site.isPrimary}<Badge tone="accent">Primary</Badge>{/if}
									</div>
									<p class="text-sm whitespace-pre-line text-fg-muted">
										{addressLines(site) || 'No address'}
									</p>
									<p class="text-sm text-fg-muted">
										{site.timezone} · {hoursSummary(site.hours)}
									</p>
									{#if data.map || canManage}
										<div class="mt-1 flex gap-2">
											{#if data.map}
												<Button
													size="sm"
													onclick={() => showMap(site.id)}
													aria-label="Map of {site.name}"
												>
													<MapIcon size={14} /> Map
												</Button>
												{#if directions(site)}
													<Button
														size="sm"
														href={directions(site)!}
														target="_blank"
														rel="noopener noreferrer"
														aria-label="Directions to {site.name}"
													>
														<Navigation size={14} /> Directions
													</Button>
												{/if}
											{/if}
											{#if canManage}
												<Button
													size="sm"
													onclick={() => editSite(site.id)}
													aria-label="Edit {site.name}"
												>
													Edit
												</Button>
												<form
													method="POST"
													action="?/archiveSite"
													use:enhance={saved('Site archived.')}
												>
													<input type="hidden" name="id" value={site.id} />
													<Button
														size="sm"
														variant="ghost"
														type="submit"
														aria-label="Archive {site.name}"
													>
														Archive
													</Button>
												</form>
											{/if}
										</div>
									{/if}
								</li>
							{/each}
						</ul>
					{/if}
				</div>
			{/if}
			{#if value === 'assets' && data.assets}
				<Card title="Assets">
					{#snippet actions()}
						{#if data.canWriteAssets}
							<Button href={`${resolve('/(app)/assets/new')}?org=${data.org.id}`}>
								<Plus size={16} /> New Asset
							</Button>
						{/if}
					{/snippet}
					{#if data.assets.length === 0}
						<p class="text-sm text-fg-muted">No assets yet.</p>
					{:else}
						<ul class="flex flex-col divide-y divide-border" aria-label="{noun} assets">
							{#each data.assets as asset (asset.id)}
								<li class="flex items-center justify-between gap-2 py-2 first:pt-0">
									<span>
										<a
											class="text-fg hover:underline"
											href={resolve('/(app)/assets/[id]', { id: asset.id })}
										>
											{asset.name}
										</a>
										<span class="text-xs text-fg-subtle">{asset.typeName}</span>
									</span>
									<span class="text-xs text-fg-muted">
										{asset.status}{asset.contactName ? ` · ${asset.contactName}` : ''}
									</span>
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{/if}
			{#if value === 'assets' && data.discovery}
				{@const d = data.discovery}
				<Card
					title="Network Discovery"
					description="Scans of this client's networks through its own agent devices find the devices that can't run the agent."
				>
					<div class="flex flex-col gap-3">
						<form
							method="POST"
							action="?/discovery"
							use:enhance={saved(
								d.settings.enabled
									? 'Network discovery is off for this client.'
									: 'Network discovery is on for this client.'
							)}
							class="flex flex-wrap items-center gap-3"
						>
							<label class="flex items-center gap-2 text-sm text-fg">
								<Switch
									name="enabled"
									checked={d.settings.enabled}
									disabled={!d.canManage}
									aria-label="Network discovery for this client"
									onchange={(e: Event) =>
										(e.currentTarget as HTMLInputElement).form?.requestSubmit()}
								/>
								{d.settings.enabled ? 'On' : 'Off'}
							</label>
							{#if !d.settings.clientAllowed}
								<Badge tone="warning">The client switched it off in the portal</Badge>
							{/if}
						</form>
						<p class="text-[13px] text-fg-muted">
							{d.profiles}
							{d.profiles === 1 ? 'profile' : 'profiles'}.
							<a
								class="font-semibold text-accent hover:underline"
								href="{resolve('/(app)/assets/discovery')}?tab=profiles&org={data.org.id}"
							>
								{d.canManage ? 'Set Up Profiles' : 'See Profiles'}
							</a>
						</p>
					</div>
				</Card>
			{/if}
			{#if value === 'documentation' && data.documents}
				<Card
					title="Documentation"
					description="This {noun.toLowerCase()}'s knowledge base articles: how their systems are set up and run."
				>
					{#snippet actions()}
						{#if data.canWriteDocs}
							<Button href={`${resolve('/(app)/knowledge/new')}?org=${data.org.id}`}>
								<Plus size={16} /> New Document
							</Button>
						{/if}
					{/snippet}
					{#if data.documents.length === 0}
						<p class="text-sm text-fg-muted">No documentation yet.</p>
					{:else}
						<ul class="flex flex-col divide-y divide-border" aria-label="Documentation">
							{#each data.documents as doc (doc.id)}
								<li class="flex items-center justify-between gap-2 py-2 first:pt-0">
									<a
										class="text-fg hover:underline"
										href={resolve('/(app)/knowledge/[id]', { id: doc.id })}
									>
										{doc.title}
									</a>
									<span class="text-xs text-fg-subtle">
										{doc.categoryName ?? ''}{doc.status !== 'published'
											? ` · ${doc.status === 'in_review' ? 'In review' : doc.status === 'archived' ? 'Archived' : 'Draft'}`
											: ''}
									</span>
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{/if}
			{#if value === 'users' && data.users}
				<Card title="Users">
					{#snippet actions()}
						<a href={resolve('/(app)/settings/users')} class="text-sm text-accent hover:underline">
							Manage Users
						</a>
					{/snippet}
					{#if data.users.length === 0}
						<p class="text-sm text-fg-muted">No one holds a role at {data.org.name} itself.</p>
					{:else}
						<table class="w-full text-left text-sm" aria-label="Users">
							<thead class="text-xs tracking-wide text-fg-muted uppercase">
								<tr>
									<th scope="col" class="py-2 font-medium">Name</th>
									<th scope="col" class="py-2 font-medium">Role</th>
									<th scope="col" class="py-2 font-medium">Sub-organizations</th>
								</tr>
							</thead>
							<tbody>
								{#each data.users as a (a.id)}
									<tr class="border-t border-border">
										<td class="py-2">
											{#if a.userId}
												<a
													class="font-medium text-fg hover:text-accent"
													href={resolve('/(app)/settings/users/[id]', { id: a.userId })}
												>
													{a.userName}
												</a>
												<span class="text-fg-muted">{a.userEmail}</span>
											{:else if a.teamId}
												<a
													class="font-medium text-fg hover:text-accent"
													href={resolve('/(app)/settings/teams/[id]', { id: a.teamId })}
												>
													{a.teamName}
												</a>
												<Badge>Team</Badge>
											{/if}
										</td>
										<td class="py-2">{a.roleName}</td>
										<td class="py-2 text-fg-muted">{a.inherit ? 'Included' : 'Not included'}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					{/if}
				</Card>
			{/if}
			{#if value === 'portal' && data.portal}
				<PortalPanel
					accounts={data.portal.accounts}
					providers={data.portal.providers}
					canManage={data.portal.canManage}
				/>
			{/if}
			{#if value === 'agreements' && data.agreements}
				<AgreementsPanel
					agreements={data.agreements}
					usage={data.agreementUsage}
					workTypes={data.workTypes}
					assetTypes={data.assetTypes}
					products={data.products}
					slaPolicies={data.slaPolicies}
					canManage={data.canManageAgreements}
					canSign={data.canSignAgreements}
					provider={!isClient}
					errors={form && 'agreement' in form && form.agreement && 'errors' in form.agreement
						? (form.agreement.errors ?? {})
						: {}}
				/>
			{/if}
			{#if value === 'compliance' && data.programs}
				<Card title="Compliance Programs">
					{#snippet actions()}
						<a
							href="{resolve('/(app)/compliance/risks')}?org={data.org.id}"
							class="text-sm text-accent hover:underline"
						>
							Risks
						</a>
					{/snippet}
					{#if data.programs.length === 0}
						<p class="text-sm text-fg-muted">No compliance programs for {data.org.name} yet.</p>
					{:else}
						<ul class="divide-y divide-border" aria-label="Compliance programs">
							{#each data.programs as p (p.id)}
								<li class="flex flex-wrap items-center gap-3 py-2">
									<a
										href={resolve('/(app)/compliance/programs/[id]', { id: p.id })}
										class="flex-1 text-sm font-medium text-fg hover:underline"
									>
										{p.name}
									</a>
									{#each p.frameworks as f (f.versionId)}
										<span class="text-sm text-fg-muted">
											{f.frameworkName}:
											<span class="font-semibold text-fg">{f.posture.score}%</span>
										</span>
									{/each}
								</li>
							{/each}
						</ul>
					{/if}
				</Card>
			{/if}
			{#if value === 'templates'}
				<div class="flex flex-col gap-6">
					{#each data.pdfs as pdf (pdf.record)}
						<RecordPdfCard {pdf} />
					{/each}
				</div>
			{/if}
			{#if value === 'vault' && data.vaultBlocked}
				<Card>
					<NotWhileImpersonating
						title="Passwords Aren’t Available While Impersonating"
						why="The credential vault is closed while you’re viewing as someone else, even to list. End the impersonation to see it."
					/>
				</Card>
			{/if}
			{#if value === 'vault' && data.vault}
				<VaultPanel
					items={data.vault}
					canManage={data.canManageVault}
					orgId={data.org.id}
					secretLinks={data.vaultSecretLinks}
				/>
			{/if}
		{/snippet}
	</Tabs>
</div>

<Dialog
	bind:open={addingContact}
	title="Add Contact"
	description="Their primary company is {data.org.name}."
>
	<form
		id="add-contact"
		method="POST"
		action="?/contact"
		class="grid gap-3 sm:grid-cols-2"
		use:enhance={saved('Contact added.', () => (addingContact = false))}
	>
		<Field label="First name" for="first" error={contactErrors.firstName}>
			<Input id="first" name="firstName" maxlength={100} />
		</Field>
		<Field label="Last name" for="last" error={contactErrors.lastName}>
			<Input id="last" name="lastName" maxlength={100} />
		</Field>
		<Field label="Email" for="email" error={contactErrors.email}>
			<Input id="email" name="email" type="email" />
		</Field>
		<Field label="Phone" for="phone" error={contactErrors.phone}>
			<Input id="phone" name="phone" type="tel" />
		</Field>
		<div class="sm:col-span-2">
			<Field label="Job title" for="title" error={contactErrors.jobTitle}>
				<Input id="title" name="jobTitle" maxlength={200} />
			</Field>
		</div>
	</form>
	{#snippet footer()}
		<Button onclick={() => (addingContact = false)}>Cancel</Button>
		<Button type="submit" form="add-contact" variant="primary">Add Contact</Button>
	{/snippet}
</Dialog>

<Dialog
	bind:open={siteOpen}
	title={editingSite ? `Edit ${editingSite.name}` : 'Add Site'}
	description="Opening hours and the timezone will drive SLA business hours."
>
	{#if siteOpen}
		<form
			id="site-form"
			method="POST"
			action="?/site"
			use:enhance={saved(editingSite ? 'Site saved.' : 'Site added.', () => (siteOpen = false))}
		>
			<SiteForm
				site={editingSite as never}
				errors={siteErrors}
				prefix={editingSite?.id ?? 'new'}
				map={data.map}
			/>
		</form>
	{/if}
	{#snippet footer()}
		<Button onclick={() => (siteOpen = false)}>Cancel</Button>
		<Button type="submit" form="site-form" variant="primary">Save Site</Button>
	{/snippet}
</Dialog>

{#if data.map}
	<Dialog
		bind:open={mapOpen}
		title={mapSite ? mapSite.name : 'Site Map'}
		description={mapSite ? addressLines(mapSite).replaceAll('\n', ', ') || undefined : undefined}
		size="wide"
	>
		{#if mapOpen && mapSite}
			{#if located(mapSite)}
				<SiteMap
					map={data.map}
					latitude={mapSite.latitude}
					longitude={mapSite.longitude}
					label={mapSite.name}
					class="h-[60vh]"
				/>
			{:else}
				<p class="text-sm text-fg-muted">{locationNote(mapSite, data.map)}</p>
			{/if}
		{/if}
		{#snippet footer()}
			{#if mapSite && directions(mapSite)}
				<Button href={directions(mapSite)!} target="_blank" rel="noopener noreferrer">
					<Navigation size={14} /> Directions
				</Button>
			{/if}
			<Button onclick={() => (mapOpen = false)}>Close</Button>
		{/snippet}
	</Dialog>
{/if}

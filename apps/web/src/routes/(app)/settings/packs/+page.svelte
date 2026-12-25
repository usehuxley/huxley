<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Dialog, EmptyState, Field, Input } from '@usehuxley/ui';
	import { Eye, Package } from '@lucide/svelte';
	import PackItemViewer from '#lib/packs/PackItemViewer.svelte';
	import { compareVersions, newest as newestOf } from '#lib/packs/versions.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	let review = $derived(form && 'review' in form ? form.review : undefined);
	// The organization the review is for (installing goes there).
	let reviewOrg = $derived(form && 'orgId' in form && form.orgId ? form.orgId : data.orgId);
	let conflicts = $derived(review?.items.filter((i) => i.action === 'conflict') ?? []);
	// The item being read, before installing.
	let viewing = $state<NonNullable<typeof review>['items'][number] | null>(null);
	let viewerOpen = $state(false);
	// The knowledge page being read.
	type ReviewPage = NonNullable<NonNullable<typeof review>['project']>['pages'][number];
	let viewingPage = $state<ReviewPage | null>(null);
	let pageViewerOpen = $state(false);
	let archivedProject = $derived(review?.project?.action === 'archived');
	const pageActions: Record<string, string> = {
		add: 'Adds',
		update: 'Updates',
		same: 'No changes',
		kept_edited: 'Stays',
		kept_existing: 'Stays',
		removed: 'Stays'
	};
	const pageNotes: Record<string, string> = {
		kept_edited:
			"Changed here since the pack installed it: yours stays, and the pack's isn't written.",
		kept_existing: "A page here already has this slug: it stays, and the pack's isn't written.",
		removed: 'No longer in the pack: it stays as it is.'
	};
	const kinds: Record<string, string> = {
		integrations: 'Integration',
		workflows: 'Workflow (published, triggers off)',
		forms: 'Form',
		scripts: 'Script',
		snippets: 'Snippet',
		kb_templates: 'Knowledge template',
		templates: 'Template',
		datasets: 'Dataset (its definition; rows are kept)',
		frameworks: 'Compliance framework (for the whole instance)',
		standards: 'Advisory standards (for the whole instance)'
	};
	const actions: Record<string, string> = {
		add: 'Adds',
		update: 'Updates',
		conflict: 'Conflict'
	};
	const trustLabels: Record<string, string> = {
		built_in: 'Built in',
		trusted: 'Signed, trusted',
		unknown_signer: 'Signed by an unknown key',
		unsigned: 'Unsigned'
	};
	const trustLabel = (status: string) => trustLabels[status] ?? status;
	const trustTone = (status: string) =>
		status === 'trusted' || status === 'built_in' ? 'success' : 'warning';
	let installedKeys = $derived(new Set(data.installed.map((p) => p.key)));
	let installedVersions = $derived<Record<string, string>>(
		Object.fromEntries(data.installed.map((p) => [p.key, p.version]))
	);
	// The newest version offered for each pack: built in, or in a registry.
	let available = $derived.by(() => {
		const offered: Record<string, string> = {};
		const offer = (key: string, version: string | undefined) => {
			const best = newestOf([offered[key], version]);
			if (best) offered[key] = best;
		};
		for (const pack of data.builtin) offer(pack.key, pack.version);
		for (const registry of data.registries) {
			for (const pack of registry.packs) offer(pack.key, pack.versions[0]?.version);
		}
		return offered;
	});
	/** A newer version than the one installed, if one's offered. */
	const updateFor = (key: string): string | undefined => {
		const have = installedVersions[key];
		const offered = available[key];
		return have && offered && compareVersions(offered, have) > 0 ? offered : undefined;
	};
	const exportKinds = [
		['integrations', 'Integrations'],
		['workflows', 'Workflows (their drafts)'],
		['forms', 'Forms'],
		['scripts', 'Scripts'],
		['snippets', 'Snippets'],
		['reports', 'Reports'],
		['reportBlocks', 'Report blocks'],
		['widgets', 'Widgets'],
		['dashboards', 'Dashboards (shared ones, with the widgets they place)'],
		['kbTemplates', 'Knowledge templates'],
		['datasets', 'Datasets (their columns, not their rows)']
	] as const;
	/** The connections an installed pack needs, if any. */
	const connectionsOf = (key: string) =>
		data.packConnections.find((p) => p.packKey === key)?.connections ?? [];
	const optionLabel = (o: { name: string; key: string; orgName: string; status: string }) =>
		`${o.name} (${o.orgName})${o.status === 'needs_auth' ? ': needs sign-in' : ''}`;
	let hasExportable = $derived(exportKinds.some(([k]) => data.exportable[k].length > 0));
</script>

<PageTitle title="Packs · Settings" />

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h2 class="text-xl font-semibold text-fg">Packs</h2>
			<p class="mt-1 text-sm text-fg-muted">
				Packs bundle integrations, workflows, forms, scripts, snippets, knowledge templates and more
				to share between instances.
			</p>
		</div>
		{#if data.orgs.length > 1}
			<form method="GET" class="flex items-end gap-2">
				<Field label="Organization" for="pack-org">
					<select
						id="pack-org"
						name="org"
						class="rounded-control border border-border bg-surface px-2 py-1.5 text-sm"
						onchange={(e) => e.currentTarget.form?.requestSubmit()}
					>
						{#each data.orgs as org (org.id)}
							<option value={org.id} selected={org.id === data.orgId}>{org.name}</option>
						{/each}
					</select>
				</Field>
			</form>
		{/if}
	</header>
	{#if form && 'message' in form && form.message}
		<p class="text-sm text-fg" role="status">{form.message}</p>
	{/if}

	{#if review}
		<Card title="Review {review.name} {review.version}" description={review.description}>
			<div class="flex flex-col gap-4 text-sm" data-testid="pack-review">
				<p class="flex flex-wrap items-center gap-2">
					<span class="font-mono text-xs text-fg-muted">{review.key}</span>
					{#if review.publisher}<span>by {review.publisher}</span>{/if}
					<Badge tone={trustTone(review.trust.status)}>{trustLabel(review.trust.status)}</Badge>
					{#if review.installedVersion}
						{#if review.versionChange === 'downgrade'}
							<Badge tone="danger">Older than the installed {review.installedVersion}</Badge>
						{:else if review.versionChange === 'same'}
							<Badge tone="neutral">Reinstalls {review.installedVersion}</Badge>
						{:else}
							<Badge tone="info">Upgrades {review.installedVersion}</Badge>
						{/if}
					{/if}
				</p>
				{#if review.versionChange === 'downgrade'}
					<p class="rounded-control bg-warning-soft p-3 text-warning" role="alert">
						This is an older version than the one installed ({review.installedVersion}). Installing
						it goes back to what this version has.
					</p>
				{/if}
				{#if review.trustChange}
					<p class="rounded-control bg-warning-soft p-3 text-warning" role="alert">
						{review.trustChange} Check with the publisher that this upgrade is theirs.
					</p>
				{/if}
				{#if review.trust.status !== 'trusted' && review.trust.status !== 'built_in'}
					<p class="rounded-control bg-warning-soft p-3 text-warning" role="alert">
						{#if review.trust.status === 'unsigned'}
							Nobody vouches for this pack. Install it only if you trust where it came from.
						{:else}
							It's signed, but with a key this instance doesn't trust:
							<code class="font-mono text-xs break-all">{review.trust.key}</code>. Check it with the
							publisher before installing.
						{/if}
					</p>
				{/if}

				<div>
					<h3 class="font-medium text-fg">What It Adds</h3>
					<ul class="mt-1 flex flex-col divide-y divide-border" aria-label="Pack contents">
						{#each review.items as item, i (i)}
							<li class="flex items-center justify-between gap-4 py-2">
								<span>
									{kinds[item.kind] ?? item.kind} <code class="font-mono text-xs">{item.key}</code>
									{#if item.changedHere}
										<span class="block text-xs text-warning">
											{item.kind === 'workflows'
												? "Edited here since it was installed: the update publishes the pack's version over it (yours stay in its history)."
												: item.kind === 'kb_templates'
													? 'Changed here since it was installed: the update replaces your changes (its category stays).'
													: 'Changed here since it was installed: the update saves a new version over yours (yours stays in its history).'}
										</span>
									{/if}
									{#if item.draftChoice}
										<label class="mt-1 flex items-center gap-2 text-xs text-fg">
											<input
												type="checkbox"
												name="replaceDrafts"
												value="{item.kind}/{item.key}"
												form="install-form"
											/>
											Has unpublished changes here. Replace them with the pack's version (unticked: they're
											kept, and this item isn't upgraded)
										</label>
									{/if}
									{#if item.settingsChoice}
										<label class="mt-1 flex items-center gap-2 text-xs text-fg">
											<input
												type="checkbox"
												name="replaceSettings"
												value="{item.kind}/{item.key}"
												form="install-form"
											/>
											{item.kind === 'forms'
												? "Use the pack's name, description and where it's offered (unticked: yours stay)"
												: "Use the pack's name and description (unticked: yours stay)"}
										</label>
									{/if}
									{#if item.overlayChoice}
										<label class="mt-1 flex items-center gap-2 text-xs text-fg">
											<input
												type="checkbox"
												name="replaceOverlays"
												value={item.key}
												form="install-form"
											/>
											Replace this integration's overlay with the pack's (yours has other action names,
											groups, paging or rate limit; unticked, it stays as it is)
										</label>
									{/if}
								</span>
								<span class="flex shrink-0 items-center gap-2">
									{#if item.workflowImpact?.breaking || item.integrationImpact?.diff.breaking}
										<Badge tone="danger">Breaking</Badge>
									{/if}
									{#if item.action === 'update'}
										<span class="text-xs text-fg-muted">
											{item.changes.length === 0
												? 'No changes'
												: `${item.changes.length} file${item.changes.length === 1 ? '' : 's'} changed`}
										</span>
									{/if}
									{#if item.files.length > 0}
										<Button
											type="button"
											variant="ghost"
											size="sm"
											aria-label="View {kinds[item.kind] ?? item.kind} {item.key}"
											onclick={() => {
												viewing = item;
												viewerOpen = true;
											}}
										>
											<Eye size={14} /> View
										</Button>
									{/if}
									<Badge
										tone={item.action === 'conflict'
											? 'danger'
											: item.action === 'update'
												? 'info'
												: 'neutral'}
									>
										{actions[item.action] ?? item.action}
									</Badge>
								</span>
							</li>
						{/each}
					</ul>
				</div>

				{#if review.project}
					{@const project = review.project}
					<div aria-label="Engine project" role="group">
						<h3 class="font-medium text-fg">Engine Project</h3>
						{#if project.action === 'add'}
							<p class="mt-1 text-fg-muted">
								Makes the project <span class="font-medium text-fg">{project.name}</span>
								<code class="font-mono text-xs">{project.key}</code> and puts the items in it.
							</p>
						{:else if project.action === 'join'}
							<p class="mt-1 text-fg-muted">
								Puts the items in the project
								<span class="font-medium text-fg">{project.existingName ?? project.name}</span>
								<code class="font-mono text-xs">{project.key}</code>, which is here already. Items
								already in another project stay there.
							</p>
						{:else}
							<p class="mt-1 rounded-control bg-warning-soft p-3 text-warning" role="alert">
								The project {project.existingName ?? project.name}
								<code class="font-mono text-xs">{project.key}</code> is archived here. Restore it to install
								this pack.
							</p>
						{/if}
						{#if project.pages.length}
							<ul class="mt-1 flex flex-col divide-y divide-border" aria-label="Knowledge pages">
								{#each project.pages as p (p.slug)}
									<li class="flex items-center justify-between gap-4 py-2">
										<span>
											Knowledge page {p.title} <code class="font-mono text-xs">{p.slug}</code>
											{#if pageNotes[p.action]}
												<span
													class="block text-xs {p.action === 'removed'
														? 'text-fg-muted'
														: 'text-warning'}"
												>
													{pageNotes[p.action]}
												</span>
											{/if}
										</span>
										<span class="flex shrink-0 items-center gap-2">
											{#if p.action === 'update'}
												<span class="text-xs text-fg-muted">Not changed here since installed</span>
											{/if}
											{#if p.files.length > 0}
												<Button
													type="button"
													variant="ghost"
													size="sm"
													aria-label="View knowledge page {p.slug}"
													onclick={() => {
														viewingPage = p;
														pageViewerOpen = true;
													}}
												>
													<Eye size={14} /> View
												</Button>
											{/if}
											<Badge
												tone={p.action === 'update'
													? 'info'
													: p.action === 'kept_edited' || p.action === 'kept_existing'
														? 'warning'
														: 'neutral'}
											>
												{pageActions[p.action] ?? p.action}
											</Badge>
										</span>
									</li>
								{/each}
							</ul>
						{/if}
					</div>
				{/if}

				{#if review.removed.length > 0}
					<div>
						<h3 class="font-medium text-fg">No Longer in the Pack</h3>
						<p class="text-xs text-fg-muted">
							The installed version added these and this one doesn't. They stay as they are unless
							you archive them.
						</p>
						<ul
							class="mt-1 flex flex-col divide-y divide-border"
							aria-label="Removed from the pack"
						>
							{#each review.removed as removed (`${removed.kind}/${removed.key}`)}
								<li class="flex items-center justify-between gap-4 py-2">
									<span>
										{kinds[removed.kind] ?? removed.kind}
										<code class="font-mono text-xs">{removed.key}</code>
									</span>
									{#if removed.archivable}
										<label class="flex items-center gap-2 text-xs text-fg">
											<input
												type="checkbox"
												name="archiveRemoved"
												value="{removed.kind}/{removed.key}"
												form="install-form"
											/>
											Archive it
										</label>
									{:else}
										<span class="text-xs text-fg-muted">Stays</span>
									{/if}
								</li>
							{/each}
						</ul>
					</div>
				{/if}

				{#if review.connections.length}
					<div role="group" aria-label="Connections It Needs">
						<h3 class="font-medium text-fg">Connections It Needs</h3>
						<p class="text-xs text-fg-muted">
							Its workflows use the connection you choose here, whatever its name. You can change it
							later under Installed here.
						</p>
						<ul class="mt-1 flex flex-col divide-y divide-border">
							{#each review.connections as need (need.alias)}
								<li class="flex flex-wrap items-center justify-between gap-3 py-2">
									<span>
										<span class="text-fg">{need.integrationName ?? need.integration}</span>
										<code class="font-mono text-xs">{need.alias}</code>
										{#if need.description}
											<span class="block text-xs text-fg-muted">{need.description}</span>
										{/if}
									</span>
									{#if need.options.length}
										<label class="flex items-center gap-2 text-xs text-fg">
											<span>Connection</span>
											<select
												name="connection.{need.alias}"
												form="install-form"
												aria-label="Connection for {need.alias}"
												class="rounded-control border border-border bg-surface px-2 py-1 text-sm text-fg"
											>
												{#if !need.selected}
													<option value="">Choose later</option>
												{/if}
												{#each need.options as option (option.id)}
													<option value={option.id} selected={option.id === need.selected}>
														{optionLabel(option)}
													</option>
												{/each}
											</select>
										</label>
									{:else if need.integrationId}
										<span class="text-xs text-warning">
											No connection to {need.integrationName ?? need.integration} yet:
											<a
												class="text-accent hover:underline"
												href={resolve('/(app)/integrations/[id]', { id: need.integrationId })}
											>
												Add One
											</a>. The pack uses it when it's the only one.
										</span>
									{:else}
										<span class="text-xs text-warning">
											No connection yet. After installing, add one to
											{need.integrationName ?? need.integration} under Integrations: the pack uses it
											when it's the only one.
										</span>
									{/if}
								</li>
							{/each}
						</ul>
					</div>
				{/if}

				<div>
					<h3 class="font-medium text-fg">Where It Connects</h3>
					{#if review.egress.length}
						<ul class="mt-1 flex flex-wrap gap-1" aria-label="Egress domains">
							{#each review.egress as host (host)}
								<li>
									<code class="rounded bg-surface-sunken px-1.5 py-0.5 font-mono text-xs">
										{host}
									</code>
								</li>
							{/each}
						</ul>
					{:else}
						<p class="mt-1 text-fg-muted">No fixed hosts.</p>
					{/if}
				</div>

				{#if review.scripts.length}
					<div>
						<h3 class="font-medium text-fg">Scripts It Adds</h3>
						<p class="mt-1 text-fg-muted">
							{review.scripts.map((s) => `${s.key} (${s.language})`).join(', ')}. They run in
							sandboxes on your runners.
						</p>
					</div>
				{/if}

				{#if conflicts.length}
					<p class="text-danger" role="alert">
						Something else here already uses
						{conflicts.map((c) => c.key).join(', ')}. Rename or remove it to install this pack:
						packs never overwrite what they didn't install.
					</p>
				{/if}

				<form
					method="POST"
					action="?org={reviewOrg}&/install"
					id="install-form"
					use:enhance
					class="flex gap-2"
				>
					<input type="hidden" name="uploadId" value={review.uploadId} />
					<input type="hidden" name="orgId" value={reviewOrg} />
					<input type="hidden" name="version" value={review.version} />
					<Button type="submit" disabled={conflicts.length > 0 || archivedProject}>
						{review.versionChange === 'downgrade'
							? 'Roll Back'
							: review.versionChange === 'same'
								? 'Reinstall'
								: review.installedVersion
									? 'Upgrade'
									: 'Install'}
					</Button>
				</form>
			</div>
		</Card>
	{/if}

	<Card title="Installed Here">
		{#if data.installed.length === 0}
			<EmptyState title="No packs installed" description="Upload one below.">
				{#snippet icon()}<Package size={20} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Installed packs">
				{#each data.installed as pack (pack.key)}
					<li class="flex items-center justify-between gap-4 py-3 text-sm first:pt-0 last:pb-0">
						<div>
							<p class="font-medium text-fg">{pack.name} {pack.version}</p>
							<p class="text-xs text-fg-muted">
								<span class="font-mono">{pack.key}</span>
								{#if pack.publisher}· {pack.publisher}{/if}
								· installed {new Date(pack.installedAt).toLocaleString()}
							</p>
							{#each connectionsOf(pack.key) as need (need.alias)}
								<form
									method="POST"
									action="?org={data.orgId}&/bindConnection"
									use:enhance
									class="mt-1 flex flex-wrap items-center gap-2 text-xs"
									aria-label="{pack.name} connection {need.alias}"
								>
									<input type="hidden" name="orgId" value={data.orgId} />
									<input type="hidden" name="packKey" value={pack.key} />
									<input type="hidden" name="alias" value={need.alias} />
									<span class="text-fg-muted">
										{need.integrationName ?? need.integration} connection
										<code class="font-mono">{need.alias}</code>:
									</span>
									{#if need.options.length}
										<select
											name="connectionId"
											aria-label="Connection for {need.alias}"
											class="rounded-control border border-border bg-surface px-2 py-1 text-xs text-fg"
										>
											<option value="" selected={!need.selected}>
												{need.options.length === 1 ? 'The only one (automatic)' : 'Not chosen'}
											</option>
											{#each need.options as option (option.id)}
												<option value={option.id} selected={option.id === need.selected}>
													{optionLabel(option)}
												</option>
											{/each}
										</select>
										<Button type="submit" size="sm" variant="ghost">Save</Button>
									{:else}
										<span class="text-warning">None yet.</span>
										{#if need.integrationId}
											<a
												class="text-accent hover:underline"
												href={resolve('/(app)/integrations/[id]', { id: need.integrationId })}
											>
												Add a Connection
											</a>
										{/if}
									{/if}
									{#if need.options.length > 1 && !need.selected}
										<span class="text-warning">
											Choose one: its workflows can't run until you do.
										</span>
									{/if}
								</form>
							{/each}
						</div>
						<span class="flex flex-wrap items-center justify-end gap-2">
							{#each data.history.filter((h) => h.key === pack.key && h.version !== pack.version) as earlier (earlier.id)}
								<form method="POST" action="?org={data.orgId}&/rollback" use:enhance>
									<input type="hidden" name="historyId" value={earlier.id} />
									<input type="hidden" name="orgId" value={data.orgId} />
									<Button
										type="submit"
										variant="ghost"
										size="sm"
										title="Installed {new Date(
											earlier.installedAt
										).toLocaleString()}: review it, then install it again"
									>
										Roll Back to {earlier.version}
									</Button>
								</form>
							{/each}
							{#if updateFor(pack.key)}
								<Badge tone="info">Update available: {updateFor(pack.key)}</Badge>
							{/if}
							<Badge tone={trustTone(pack.trust)}>{trustLabel(pack.trust)}</Badge>
						</span>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>

	{#if data.builtin.length}
		<Card title="Built-In Packs" description="Shipped with Huxley.">
			<ul class="flex flex-col divide-y divide-border" aria-label="Built-in packs">
				{#each data.builtin as pack (pack.key)}
					<li class="flex items-center justify-between gap-4 py-3 text-sm first:pt-0 last:pb-0">
						<div>
							<p class="font-medium text-fg">{pack.name} {pack.version}</p>
							<p class="text-xs text-fg-muted">{pack.description}</p>
						</div>
						<form method="POST" action="?org={data.orgId}&/reviewBuiltin" use:enhance>
							<input type="hidden" name="orgId" value={data.orgId} />
							<input type="hidden" name="key" value={pack.key} />
							<Button type="submit" variant="secondary" size="sm" aria-label="Review {pack.name}">
								{installedKeys.has(pack.key)
									? compareVersions(pack.version, installedVersions[pack.key] ?? pack.version) > 0
										? `Review the Update to ${pack.version}`
										: 'Review Again'
									: 'Review'}
							</Button>
						</form>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}

	{#each data.registries as registry (registry.registry)}
		<Card
			title={registry.name}
			description="A pack registry ({registry.url}). Reviewing downloads the pack and checks it against the registry's index; you see what it adds before anything changes."
		>
			{#snippet actions()}
				{#if registry.signed}<Badge tone="success">Signed index</Badge>{/if}
			{/snippet}
			{#if registry.error}
				<p role="alert" class="text-sm text-danger">Couldn't read it: {registry.error}</p>
			{:else if registry.packs.length === 0}
				<p class="text-sm text-fg-muted">It has no packs.</p>
			{:else}
				<ul class="flex flex-col divide-y divide-border" aria-label="{registry.name} packs">
					{#each registry.packs as pack (pack.key)}
						{@const newest = pack.versions[0]}
						<li
							class="flex flex-wrap items-center justify-between gap-4 py-3 text-sm first:pt-0 last:pb-0"
						>
							<div class="min-w-0">
								<p class="font-medium text-fg">{pack.name}</p>
								<p class="text-xs text-fg-muted">
									<span class="font-mono">{pack.key}</span>{pack.publisher
										? ` · by ${pack.publisher}`
										: ''}
								</p>
								{#if pack.description}<p class="mt-1 text-xs text-fg-muted">
										{pack.description}
									</p>{/if}
							</div>
							<div class="flex flex-wrap items-center gap-2">
								{#if pack.installed && newest && compareVersions(newest.version, pack.installed) > 0}
									<Badge tone="info">
										{pack.installed} installed · {newest.version} available
									</Badge>
								{:else if pack.installed}
									<Badge>Installed</Badge>
								{/if}
								<Badge tone={pack.trusted ? 'success' : newest?.signedBy ? 'warning' : 'neutral'}>
									{pack.trusted
										? 'Signed, trusted'
										: newest?.signedBy
											? 'Signed by an unknown key'
											: 'Unsigned'}
								</Badge>
								<form
									method="POST"
									action="?org={data.orgId}&/reviewRegistry"
									use:enhance
									class="flex items-center gap-2"
								>
									<input type="hidden" name="orgId" value={data.orgId} />
									<input type="hidden" name="registry" value={registry.registry} />
									<input type="hidden" name="key" value={pack.key} />
									<label class="sr-only" for="version-{registry.registry}-{pack.key}">
										Version
									</label>
									<select
										id="version-{registry.registry}-{pack.key}"
										name="version"
										class="h-8 rounded-control border border-border-strong bg-surface px-2 text-sm text-fg"
									>
										{#each pack.versions as v (v.version)}
											<option value={v.version}>{v.version}</option>
										{/each}
									</select>
									<Button
										type="submit"
										variant="secondary"
										size="sm"
										aria-label="Review {pack.name}"
									>
										Review
									</Button>
								</form>
							</div>
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
	{/each}

	<Card
		title="Install a Pack"
		description="Upload a .hxpack file. You'll see what it adds before anything changes."
	>
		<form
			method="POST"
			action="?org={data.orgId}&/upload"
			enctype="multipart/form-data"
			use:enhance
			class="flex flex-wrap items-end gap-3"
		>
			<input type="hidden" name="orgId" value={data.orgId} />
			<Field label="Pack file" for="pack-file">
				<input id="pack-file" name="pack" type="file" accept=".hxpack" required class="text-sm" />
			</Field>
			<Button type="submit" variant="secondary">Review</Button>
		</form>
	</Card>

	<Card
		title="Export a Pack"
		description="Bundle this organization's items to install elsewhere. Connections and secrets are never included. Sign it with huxley pack sign."
	>
		{#if !hasExportable}
			<p class="text-sm text-fg-muted">Nothing here to export yet.</p>
		{:else}
			<form
				method="POST"
				action={resolve('/(app)/settings/packs/export')}
				class="flex flex-col gap-4"
			>
				<input type="hidden" name="orgId" value={data.orgId} />
				<div class="grid gap-3 sm:grid-cols-2">
					<Field label="Pack key" for="export-key" hint="owner/name, lowercase">
						<Input
							id="export-key"
							name="key"
							required
							pattern="[a-z][a-z0-9\-]*/[a-z][a-z0-9\-]*"
						/>
					</Field>
					<Field label="Pack name" for="export-name">
						<Input id="export-name" name="name" required maxlength={200} />
					</Field>
					<Field label="Version" for="export-version" hint="e.g. 1.0.0">
						<Input id="export-version" name="version" required value="1.0.0" />
					</Field>
					<Field label="Publisher" for="export-publisher">
						<Input id="export-publisher" name="publisher" maxlength={200} />
					</Field>
				</div>
				<Field label="Description" for="export-description">
					<Input id="export-description" name="description" maxlength={2000} />
				</Field>
				{#each exportKinds as [kind, label] (kind)}
					{#if data.exportable[kind].length}
						<fieldset class="text-sm">
							<legend class="font-medium text-fg">{label}</legend>
							<div class="mt-1 flex flex-wrap gap-x-4 gap-y-1">
								{#each data.exportable[kind] as item (item.id)}
									<label class="flex items-center gap-1.5">
										<input type="checkbox" name={kind} value={item.id} />
										{item.name} <span class="font-mono text-xs text-fg-muted">{item.key}</span>
									</label>
								{/each}
							</div>
						</fieldset>
					{/if}
				{/each}
				<div><Button type="submit" variant="secondary">Download Pack</Button></div>
			</form>
		{/if}
	</Card>
</div>

{#if viewingPage}
	<Dialog
		bind:open={pageViewerOpen}
		title="Knowledge Page: {viewingPage.title}"
		description="As it is in the pack. Nothing is installed until you install the pack."
		size="wide"
	>
		<PackItemViewer kind="knowledge" changes={viewingPage.changes} files={viewingPage.files} />
	</Dialog>
{/if}

{#if viewing}
	<Dialog
		bind:open={viewerOpen}
		title="{kinds[viewing.kind] ?? viewing.kind}: {viewing.key}"
		description="As it is in the pack. Nothing is installed until you install the pack."
		size="wide"
	>
		<PackItemViewer
			kind={viewing.kind}
			changes={viewing.changes}
			workflowImpact={viewing.workflowImpact ?? null}
			integrationImpact={viewing.integrationImpact ?? null}
			files={[
				...viewing.files,
				...(viewing.overlayChoice
					? [
							{
								path: 'Your overlay (installed)',
								language: 'json',
								text: viewing.overlayChoice.installed,
								truncated: false
							}
						]
					: []),
				...(viewing.settingsChoice
					? [
							{
								path: 'Your settings (installed)',
								language: 'json',
								text: viewing.settingsChoice.installed,
								truncated: false
							},
							{
								path: "The pack's settings",
								language: 'json',
								text: viewing.settingsChoice.pack,
								truncated: false
							}
						]
					: [])
			]}
		/>
	</Dialog>
{/if}

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import type { SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/lists/enhance.ts';
	import { Badge, Button, Card, Field, Input, Select, toast } from '@usehuxley/ui';
	import { HOSTS, PROVIDER_OPTIONS, repositoryUrl, type GitProvider } from '#lib/git-sync.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let c = $derived(data.connection);
	let errors: Record<string, string> = $derived(
		(form as { errors?: Record<string, string> } | null)?.errors ?? {}
	);
	// svelte-ignore state_referenced_locally
	let provider = $state<GitProvider>(data.connection?.provider ?? 'github');
	let host = $derived(HOSTS[provider]);
	const modes = [
		{ value: 'direct', label: 'Commit to the branch' },
		{ value: 'pull_request', label: 'Open a pull request into the branch' }
	];
	const actionLabel: Record<string, string> = {
		added: 'Added',
		changed: 'Changed',
		moved: 'Moved',
		removed: 'Removed'
	};

	const webUrl = (conn: NonNullable<typeof c>) =>
		repositoryUrl(conn.provider, conn.apiUrl, conn.repository);

	const said: SubmitFunction =
		({ formElement }) =>
		async ({ result, update }) => {
			await update({ reset: false });
			// The token isn't shown again once it's saved.
			const token = formElement.querySelector<HTMLInputElement>('input[name="token"]');
			if (token && result.type === 'success') token.value = '';
			const back = (
				result.type === 'success' || result.type === 'failure' ? result.data : undefined
			) as { message?: string; errors?: Record<string, string> } | undefined;
			if (result.type === 'failure' && back?.errors && Object.keys(back.errors).length > 0) return;
			if (back?.message)
				toast.push({ title: back.message, tone: result.type === 'success' ? 'success' : 'danger' });
		};
</script>

<PageTitle title="Git Sync · Settings" />

<div class="flex flex-col gap-6">
	<header class="flex flex-wrap items-end justify-between gap-4">
		<div>
			<h2 class="text-xl font-semibold text-fg">Git Sync</h2>
			<p class="mt-1 text-sm text-fg-muted">
				Commit what this organization publishes to a Git repository on GitHub, GitLab, Gitea,
				Forgejo, Bitbucket or Azure DevOps: workflows (as
				<code>huxley workflows pull</code> writes them), forms, scripts, snippets, integrations and knowledge
				templates. Each publish becomes a commit, so the repository shows what runs and how it changed.
				To publish workflows from Git, use the CI pipelines in the docs.
			</p>
		</div>
		{#if data.orgs.length > 1}
			<form method="GET" class="flex items-end gap-2">
				<Field label="Organization" for="gs-org">
					<select
						id="gs-org"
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

	{#if c}
		<Card title="Status">
			{#snippet actions()}
				<form method="POST" action="?/test" use:enhance={said}>
					<input type="hidden" name="orgId" value={data.orgId} />
					<Button type="submit" size="sm">Check the Connection</Button>
				</form>
				<form method="POST" action="?/resync" use:enhance={said}>
					<input type="hidden" name="orgId" value={data.orgId} />
					<Button type="submit" size="sm">Sync Everything</Button>
				</form>
			{/snippet}
			<dl class="grid gap-x-6 gap-y-3 text-sm sm:grid-cols-[max-content_1fr]">
				<dt class="text-fg-muted">Repository</dt>
				<dd class="min-w-0 break-words">
					<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- an outside address -->
					<a class="text-accent hover:underline" href={webUrl(c)} target="_blank" rel="noreferrer">
						{c.repository}
					</a>
					<span class="text-fg-muted"> · {c.branch}{c.folder ? ` · ${c.folder}/` : ''}</span>
				</dd>
				<dt class="text-fg-muted">State</dt>
				<dd class="flex flex-wrap items-center gap-2">
					{#if !c.enabled}
						<Badge tone="warning">Paused</Badge>
					{:else if c.lastError}
						<Badge tone="danger">Failing</Badge>
					{:else if c.resync}
						<Badge>Syncing</Badge>
					{:else}
						<Badge tone="success">Up to date</Badge>
					{/if}
					<span class="text-fg-muted">
						{c.files}
						{c.files === 1 ? 'file' : 'files'}{c.lastSyncedAt
							? ` · checked ${ago(c.lastSyncedAt)}`
							: ''}
					</span>
				</dd>
				{#if c.changeUrl}
					<dt class="text-fg-muted">Pull request</dt>
					<dd>
						<!-- eslint-disable svelte/no-navigation-without-resolve -- an outside address -->
						<a
							class="text-accent hover:underline"
							href={c.changeUrl}
							target="_blank"
							rel="noreferrer"
						>
							Open, waiting to be merged
						</a>
						<!-- eslint-enable svelte/no-navigation-without-resolve -->
					</dd>
				{/if}
				{#if c.lastError}
					<dt class="text-fg-muted">Problem</dt>
					<dd class="text-danger">
						{c.failures}
						failed {c.failures === 1 ? 'attempt' : 'attempts'}: {c.lastError}
					</dd>
				{/if}
			</dl>
		</Card>
	{/if}

	<Card
		title={c ? 'Settings' : 'Connect a repository'}
		description="The token needs read and write access to the repository's contents, and to pull requests if Huxley opens them."
	>
		<form method="POST" action="?/save" class="flex flex-col gap-4" use:enhance={said}>
			<input type="hidden" name="orgId" value={data.orgId} />
			<div class="grid gap-4 md:grid-cols-2">
				<Field label="Provider" for="gs-provider">
					<Select
						id="gs-provider"
						name="provider"
						bind:value={provider}
						options={PROVIDER_OPTIONS}
					/>
				</Field>
				<Field label="API address" for="gs-api" error={errors.apiUrl} hint={host.apiHint}>
					<Input
						id="gs-api"
						name="apiUrl"
						type="url"
						value={c && c.apiUrl !== HOSTS[c.provider].api ? c.apiUrl : ''}
					/>
				</Field>
				<Field label="Repository" for="gs-repo" error={errors.repository} hint={host.repository}>
					<Input id="gs-repo" name="repository" required value={c?.repository ?? ''} />
				</Field>
				<Field label="Branch" for="gs-branch" error={errors.branch}>
					<Input id="gs-branch" name="branch" required value={c?.branch ?? 'main'} />
				</Field>
				<Field
					label="Folder"
					for="gs-folder"
					error={errors.folder}
					hint="Where in the repository the files go. Leave empty for the top."
				>
					<Input id="gs-folder" name="folder" placeholder="huxley" value={c?.folder ?? ''} />
				</Field>
				<Field
					label="Changes"
					for="gs-mode"
					hint="With pull requests, changes are committed to huxley/sync, and one pull request into the branch is kept open."
				>
					<Select id="gs-mode" name="mode" value={c?.mode ?? 'direct'} options={modes} />
				</Field>
				<Field
					label="Access token"
					for="gs-token"
					error={errors.token}
					hint={`${host.token} ${c ? 'Set: leave empty to keep it.' : 'Stored encrypted.'}`}
				>
					<Input id="gs-token" name="token" type="password" autocomplete="off" required={!c} />
				</Field>
			</div>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" name="includeSystem" checked={c?.includeSystem ?? false} />
				Include built-in items (from System folders and built-in packs)
			</label>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" name="enabled" checked={c?.enabled ?? true} />
				Syncing
			</label>
			<div class="flex flex-wrap justify-between gap-2">
				{#if c}
					<Button type="submit" formaction="?/delete" formnovalidate variant="danger">
						Disconnect
					</Button>
				{:else}
					<span></span>
				{/if}
				<Button type="submit" variant="primary">{c ? 'Save' : 'Connect'}</Button>
			</div>
		</form>
	</Card>

	{#if c}
		<Card title="Recent Commits">
			{#if data.log.length === 0}
				<p class="text-sm text-fg-muted">Nothing committed yet.</p>
			{:else}
				<ul class="flex flex-col divide-y divide-border" aria-label="Recent commits">
					{#each data.log as entry (entry.id)}
						<li class="flex flex-col gap-1 py-3 text-sm first:pt-0 last:pb-0">
							<div class="flex flex-wrap items-center justify-between gap-2">
								{#if entry.error}
									<span class="text-danger">Failed: {entry.error}</span>
								{:else if entry.commitUrl}
									<!-- eslint-disable svelte/no-navigation-without-resolve -- an outside address -->
									<a
										class="font-mono text-accent hover:underline"
										href={entry.commitUrl}
										target="_blank"
										rel="noreferrer"
									>
										{entry.commitSha?.slice(0, 7)}
									</a>
									<!-- eslint-enable svelte/no-navigation-without-resolve -->
								{:else}
									<span class="font-mono">{entry.commitSha?.slice(0, 7)}</span>
								{/if}
								<span class="text-fg-muted">{ago(entry.at)}</span>
							</div>
							{#if entry.changes.length > 0}
								<ul class="flex flex-col gap-0.5 text-fg-muted">
									{#each entry.changes as change (change.path)}
										<li class="break-words">
											{actionLabel[change.action] ?? change.action}
											<span class="text-fg">{change.key}</span>{change.version
												? ` v${change.version}`
												: ''} · <span class="font-mono text-xs">{change.path}</span>
										</li>
									{/each}
								</ul>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
		</Card>
	{/if}
</div>

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArrowLeft } from '@lucide/svelte';
	import { Button, Card, Field, Input, Select, toast } from '@usehuxley/ui';
	import ProviderFields from '../ProviderFields.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let errors = $derived((form && 'errors' in form ? form.errors : {}) as Record<string, string>);
	let roleName = (id: string) => data.roles.find((r) => r.id === id)?.name ?? 'Unknown role';
	let orgName = (id: string) => data.orgs.find((o) => o.id === id)?.name ?? 'Unknown organization';
	let canGrant = $derived(data.user.grantedPermissions.includes('user:update'));
	let roleId = $state('');
	let orgId = $state('');

	// Whether the provider sends auth_time, which "Sign In Again" needs
	// (sc-299): a refused Sign In Again is certain; an ordinary sign-in
	// without it only a hint, as some send it only when asked.
	let authTime = $derived.by(() => {
		const p = data.provider;
		const when = (at: string | null | undefined) => (at ? new Date(at).toLocaleString() : '');
		if (p.signInAgainAuthTime === false)
			return {
				title: `Sign In Again doesn’t work with ${p.name}`,
				body: `On ${when(p.signInAgainAuthTimeAt)}, ${p.name} sent no auth_time when asked to sign in again, so Huxley couldn’t confirm a fresh sign-in. People who sign in only with ${p.name} can’t add a passkey until it includes auth_time in its ID tokens (often an optional claim to turn on).`
			};
		if (p.signInAgainAuthTime == null && p.signInAuthTime === false)
			return {
				title: `${p.name} may not send auth_time`,
				body: `Its last sign-in, on ${when(p.signInAuthTimeAt)}, had no auth_time. Sign In Again needs it, and people who sign in only with ${p.name} need Sign In Again to add a passkey. Some providers send it only when asked to sign in again; if yours doesn’t, set it to include auth_time in its ID tokens.`
			};
		return null;
	});

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update({ reset: result.type === 'success' });
			if (result.type === 'success' && result.data?.message) {
				toast.push({ title: String(result.data.message), tone: 'success' });
			}
		};
	};
</script>

<PageTitle title={`${data.provider.name} · Single sign-on`} />

<div class="flex flex-col gap-6">
	<a
		href={resolve('/(app)/settings/sso')}
		class="flex w-fit items-center gap-1 text-sm text-fg-muted hover:text-fg"
	>
		<ArrowLeft size={16} /> All Identity Providers
	</a>

	{#if authTime}
		<div
			role="status"
			aria-label="auth_time"
			class="flex flex-col gap-1 rounded-card border border-warning/40 bg-warning/10 px-4 py-3 text-sm text-fg"
		>
			<p class="font-medium">{authTime.title}</p>
			<p class="text-fg-muted">
				{authTime.body} Meanwhile, you can give one of them a one-time passkey grant: it lets them add
				one passkey without Sign In Again, for 30 minutes, from a sign-in after you give it.
			</p>
			{#if form && 'grantError' in form && form.grantError}
				<p role="alert" class="text-danger">{form.grantError}</p>
			{/if}
			{#if data.ssoOnly && data.ssoOnly.users.length > 0}
				<ul
					class="mt-1 flex flex-col divide-y divide-warning/20"
					aria-label={`People who sign in only with ${data.provider.name}`}
				>
					{#each data.ssoOnly.users as person (person.id)}
						<li class="flex flex-wrap items-center justify-between gap-3 py-2">
							<a
								href={resolve('/(app)/settings/users/[id]', { id: person.id })}
								class="min-w-0 hover:underline"
							>
								<span class="font-medium text-fg">{person.displayName}</span>
								<span class="text-fg-muted">{person.email}</span>
							</a>
							{#if person.grantExpiresAt}
								<span class="text-fg-muted">
									Grant waiting until {new Date(person.grantExpiresAt).toLocaleTimeString()}
								</span>
							{:else if canGrant && person.id !== data.user.id}
								<form
									method="POST"
									action="?/passkeyGrant"
									use:enhance={(event) => {
										if (
											!confirm(
												`Let ${person.displayName} add one passkey without signing in again, for the next 30 minutes? Only do this if you're sure it's them asking.`
											)
										) {
											event.cancel();
											return;
										}
										return notify(event);
									}}
								>
									<input type="hidden" name="userId" value={person.id} />
									<Button
										type="submit"
										size="sm"
										aria-label={`Give ${person.displayName} a Passkey Grant`}
									>
										Give a Passkey Grant
									</Button>
								</form>
							{/if}
						</li>
					{/each}
				</ul>
				{#if data.ssoOnly.total > data.ssoOnly.users.length}
					<p class="text-fg-muted">
						Showing {data.ssoOnly.users.length} of {data.ssoOnly.total}. Find anyone else under
						<a href={resolve('/(app)/settings/users')} class="text-accent hover:underline">
							Users
						</a>.
					</p>
				{/if}
			{:else if data.ssoOnly}
				<p class="text-fg-muted">Nobody signs in only with {data.provider.name} yet.</p>
			{:else}
				<p class="text-fg-muted">
					Give one from the person's page under
					<a href={resolve('/(app)/settings/users')} class="text-accent hover:underline">Users</a>.
				</p>
			{/if}
		</div>
	{/if}

	<Card
		title={data.provider.name}
		description={data.provider.redirectUri
			? `Redirect URI to register with the provider: ${data.provider.redirectUri}`
			: 'Set auth.public_url on the server to enable single sign-on.'}
	>
		<form method="POST" action="?/update" use:enhance={notify}>
			{#if form && 'message' in form && form.message && Object.keys(errors).length > 0}
				<p role="alert" class="mb-4 text-sm text-danger">{form.message}</p>
			{/if}
			<ProviderFields provider={data.provider} {errors} />
			<div class="mt-6"><Button type="submit" variant="primary">Save</Button></div>
		</form>
	</Card>

	<Card
		title="Role Mappings"
		description={data.provider.roleClaim
			? `Values of the “${data.provider.roleClaim}” claim grant roles. Synced at each sign-in; roles granted by hand are never removed.`
			: 'Set a role claim above to map claim values to roles.'}
	>
		<div class="flex flex-col gap-4">
			{#if form && 'mappingError' in form}
				<p role="alert" class="text-sm text-danger">{form.mappingError}</p>
			{/if}
			{#if data.provider.roleMappings.length > 0}
				<ul class="flex flex-col divide-y divide-border">
					{#each data.provider.roleMappings as mapping, index (index)}
						<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
							<p class="text-sm text-fg">
								<code class="font-mono">{mapping.claimValue}</code> → {roleName(mapping.roleId)} at
								{orgName(mapping.orgId)}{mapping.inherit ? ' and below' : ''}
							</p>
							<form method="POST" action="?/removeMapping" use:enhance={notify}>
								<input type="hidden" name="index" value={index} />
								<Button type="submit" size="sm">Remove</Button>
							</form>
						</li>
					{/each}
				</ul>
			{/if}
			<form
				method="POST"
				action="?/addMapping"
				class="flex flex-wrap items-end gap-2"
				use:enhance={notify}
			>
				<Field label="Claim value" for="claimValue">
					<Input id="claimValue" name="claimValue" required placeholder="Group id or app role" />
				</Field>
				<Field label="Role" for="roleId">
					<Select
						id="roleId"
						name="roleId"
						bind:value={roleId}
						required
						placeholder="Choose…"
						options={data.roles.map((r) => ({ value: r.id, label: r.name }))}
					/>
				</Field>
				<Field label="At" for="orgId">
					<Select
						id="orgId"
						name="orgId"
						bind:value={orgId}
						required
						placeholder="Choose…"
						options={data.orgs.map((o) => ({ value: o.id, label: o.name }))}
					/>
				</Field>
				<label class="flex h-9 items-center gap-2 text-sm text-fg">
					<input type="checkbox" name="inherit" checked /> And below
				</label>
				<Button type="submit" variant="primary">Add Mapping</Button>
			</form>
		</div>
	</Card>

	<Card
		title="Provisioning (SCIM)"
		description="Let {data.provider
			.name} create, update and deactivate people here, and manage the members of teams it syncs as groups. Deactivated or removed people are disabled and signed out; their history stays. Roles are still given to teams here."
	>
		{#if data.scim}
			{@const token = form && 'scimToken' in form ? String(form.scimToken) : null}
			{@const url = data.scim.url ?? (form && 'scimUrl' in form ? form.scimUrl : null)}
			<div class="flex flex-col gap-4 text-sm">
				<dl class="grid gap-x-6 gap-y-2 sm:grid-cols-[max-content_1fr]">
					<dt class="text-fg-muted">Tenant URL</dt>
					<dd class="font-mono break-all text-fg" data-testid="scim-url">
						{url ?? 'Set auth.public_url to show it'}
					</dd>
					<dt class="text-fg-muted">Status</dt>
					<dd class="text-fg" data-testid="scim-status">
						{#if data.scim.enabled}
							On · {data.scim.users}
							{data.scim.users === 1 ? 'person' : 'people'} and {data.scim.groups}
							{data.scim.groups === 1 ? 'team' : 'teams'} provisioned{data.scim.lastUsedAt
								? ` · last used ${new Date(data.scim.lastUsedAt).toLocaleString()}`
								: ' · not used yet'}
						{:else}
							Off
						{/if}
					</dd>
				</dl>
				{#if token}
					<div class="rounded-md border border-border bg-surface-sunken p-3" role="status">
						<p class="font-medium text-fg">Copy the secret token now. It isn’t shown again.</p>
						<p class="mt-2 font-mono break-all text-fg" data-testid="scim-token">{token}</p>
					</div>
				{/if}
				<div class="flex flex-wrap gap-2">
					<form
						method="POST"
						action="?/scimToken"
						use:enhance={({ cancel }) => {
							if (
								data.scim?.enabled &&
								!confirm('Make a new token? The current one stops working straight away.')
							)
								cancel();
							return async ({ update }) => update({ reset: false });
						}}
					>
						<Button type="submit" variant={data.scim.enabled ? 'secondary' : 'primary'}>
							{data.scim.enabled ? 'Make a New Token' : 'Turn On Provisioning'}
						</Button>
					</form>
					{#if data.scim.enabled}
						<form method="POST" action="?/scimDisable" use:enhance={notify}>
							<Button type="submit">Turn Off</Button>
						</form>
					{/if}
				</div>
			</div>
		{/if}
	</Card>

	<Card
		title="Delete Provider"
		description="Removes the provider, the identities linked to it, and the roles its mappings granted. Users are kept."
	>
		<form
			method="POST"
			action="?/delete"
			use:enhance={({ cancel }) => {
				if (!confirm(`Delete ${data.provider.name}? People can no longer sign in with it.`))
					cancel();
			}}
		>
			<Button type="submit" variant="danger">Delete Provider</Button>
		</form>
	</Card>
</div>

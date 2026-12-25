<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import ImpersonateDialog from '#lib/impersonation/ImpersonateDialog.svelte';
	import { type SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { ArrowLeft, Pencil, VenetianMask } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, Field, Input, Select, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	let roleId = $state('');
	let renaming = $state(false);
	let orgId = $state('');

	let isSelf = $derived(data.person.id === data.user.id);
	let canEdit = $derived(data.user.grantedPermissions.includes('user:update'));
	let canAssign = $derived(data.user.grantedPermissions.includes('role_assignment:manage'));
	// The API decides whether this person is within reach (ADR-144).
	let canImpersonate = $derived(
		data.user.grantedPermissions.includes('user:impersonate') &&
			!isSelf &&
			!data.user.impersonation &&
			data.person.kind === 'human' &&
			data.person.status === 'active'
	);
	let impersonating = $state(false);

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update();
			if (result.type === 'success') {
				renaming = false;
				toast.push({ title: String(result.data?.message ?? 'Saved'), tone: 'success' });
			} else if (result.type === 'failure') {
				toast.push({
					title: String(result.data?.message ?? 'Something went wrong'),
					tone: 'danger'
				});
			}
		};
	};
</script>

<PageTitle title={`${data.person.displayName} · Users`} />

<div class="flex flex-col gap-6">
	<a
		href={resolve('/(app)/settings/users')}
		class="flex w-fit items-center gap-1 text-sm text-fg-muted hover:text-fg"
	>
		<ArrowLeft size={16} /> All Users
	</a>

	<Card title={data.person.displayName} description={data.person.email}>
		{#snippet actions()}
			{#if canEdit}
				<Button size="sm" variant="ghost" onclick={() => (renaming = true)}>
					<Pencil size={14} /> Edit Name
				</Button>
			{/if}
			{#if canImpersonate}
				<Button size="sm" variant="ghost" onclick={() => (impersonating = true)}>
					<VenetianMask size={14} /> Impersonate
				</Button>
			{/if}
			{#if data.person.kind === 'service'}
				<Badge tone="info">Service account</Badge>
			{:else}
				<Badge tone={data.person.mfaEnabled ? 'success' : 'warning'}>
					{data.person.mfaEnabled ? '2FA on' : '2FA off'}
				</Badge>
			{/if}
			<Badge tone={data.person.status === 'active' ? 'success' : 'neutral'}>
				{data.person.status}
			</Badge>
		{/snippet}
		{#if canEdit && !isSelf}
			<div class="flex flex-wrap gap-2">
				<form method="POST" action="?/status" use:enhance={notify}>
					{#if data.person.status === 'active'}
						<input type="hidden" name="status" value="disabled" />
						<Button type="submit" variant="danger" size="sm">Disable and Sign Out</Button>
					{:else}
						<input type="hidden" name="status" value="active" />
						<Button type="submit" size="sm">Enable</Button>
					{/if}
				</form>
				{#if data.person.mfaEnabled && data.person.kind === 'human'}
					<form
						method="POST"
						action="?/resetMfa"
						use:enhance={(event) => {
							if (
								!confirm(
									`Remove ${data.person.displayName}'s two-factor authentication? They'll be signed out, and must add a new passkey at their next sign-in.`
								)
							) {
								event.cancel();
								return;
							}
							return notify(event);
						}}
					>
						<Button type="submit" size="sm">Reset Two-Factor Authentication</Button>
					</form>
				{/if}
				{#if data.person.kind === 'human' && data.person.status === 'active'}
					<form
						method="POST"
						action="?/sendPasswordReset"
						use:enhance={(event) => {
							if (
								!confirm(
									`Email ${data.person.displayName} a link to choose a new password? Their current password keeps working until they use it.`
								)
							) {
								event.cancel();
								return;
							}
							return notify(event);
						}}
					>
						<Button
							type="submit"
							size="sm"
							disabled={!data.emailEnabled}
							title={data.emailEnabled
								? undefined
								: 'Set up email under Settings → Email to send password resets.'}
						>
							Send Password Reset
						</Button>
					</form>
				{/if}
			</div>
			{#if !data.emailEnabled && data.person.kind === 'human'}
				<p class="mt-2 text-xs text-fg-muted">
					Password resets need email: set it up under Settings → Email.
				</p>
			{/if}
		{:else}
			<p class="text-sm text-fg-muted">
				{isSelf ? 'This is your account.' : 'You can view this user but not change them.'}
			</p>
		{/if}
	</Card>

	{#if data.passkeyGrants && data.person.kind === 'human' && (!data.passkeyGrants.ineligible || data.passkeyGrants.grants.length > 0)}
		{@const waiting = data.passkeyGrants.grants.find((g) => g.active)}
		<Card
			title="Passkey Grant"
			description="For someone who signs in only with single sign-on, at an identity provider that doesn't send auth_time: lets them add one passkey without Sign In Again. It lasts 30 minutes and works only from a sign-in after you give it. It doesn't sign them in."
		>
			<div class="flex flex-col gap-3 text-sm">
				{#if waiting}
					<div
						class="flex flex-wrap items-center justify-between gap-3"
						data-testid="grant-waiting"
					>
						<p class="text-fg">
							Waiting until {new Date(waiting.expiresAt).toLocaleTimeString()}{waiting.issuedByName
								? `, given by ${waiting.issuedByName}`
								: ''}. They sign out, sign in again, and add a passkey from their profile.
						</p>
						{#if canEdit}
							<form method="POST" action="?/revokePasskeyGrant" use:enhance={notify}>
								<input type="hidden" name="grantId" value={waiting.id} />
								<Button type="submit" size="sm" variant="ghost">Revoke</Button>
							</form>
						{/if}
					</div>
				{:else if data.passkeyGrants.ineligible}
					<p class="text-fg-muted">{data.passkeyGrants.ineligible}</p>
				{:else if canEdit && !isSelf}
					<form
						method="POST"
						action="?/issuePasskeyGrant"
						use:enhance={(event) => {
							if (
								!confirm(
									`Let ${data.person.displayName} add one passkey without signing in again, for the next 30 minutes? Only do this if you're sure it's them asking.`
								)
							) {
								event.cancel();
								return;
							}
							return notify(event);
						}}
					>
						<Button type="submit" size="sm">Give a Passkey Grant</Button>
					</form>
				{/if}
				{#if data.passkeyGrants.grants.some((g) => !g.active)}
					<ul class="flex flex-col gap-1 text-fg-muted" aria-label="Earlier passkey grants">
						{#each data.passkeyGrants.grants.filter((g) => !g.active) as g (g.id)}
							<li>
								{new Date(g.createdAt).toLocaleString()}{g.issuedByName
									? ` by ${g.issuedByName}`
									: ''}:
								{g.usedAt
									? `used ${new Date(g.usedAt).toLocaleString()}`
									: g.revokedAt
										? 'revoked'
										: 'expired unused'}
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		</Card>
	{/if}

	<Card title="Teams" description="This user also gets the roles of every team they're in.">
		{#if data.teams.length === 0}
			<p class="text-sm text-fg-muted">Not in any team.</p>
		{:else}
			<div class="flex flex-wrap gap-2">
				{#each data.teams as team (team.id)}
					<a
						href={resolve('/(app)/settings/teams/[id]', { id: team.id })}
						class="rounded-full bg-surface-sunken px-3 py-1 text-sm text-fg hover:underline"
					>
						{team.name}
					</a>
				{/each}
			</div>
		{/if}
	</Card>

	<Card title="Roles" description="What this user can do, and where.">
		{#if data.assignments.length === 0}
			<p class="text-sm text-fg-muted">No roles yet. This user can sign in but sees nothing.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border">
				{#each data.assignments as a (a.id)}
					<li class="flex items-center justify-between gap-4 py-2.5 first:pt-0">
						<div>
							<p class="text-sm font-medium text-fg">{a.roleName}</p>
							<p class="text-sm text-fg-muted">
								at {a.orgName}{a.inherit ? ' and its sub-organizations' : ' only'}
							</p>
						</div>
						{#if canAssign}
							<form method="POST" action="?/unassign" use:enhance={notify}>
								<input type="hidden" name="id" value={a.id} />
								<Button type="submit" size="sm" variant="ghost">Remove</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}

		{#if canAssign && data.roles.length > 0}
			<form
				method="POST"
				action="?/assign"
				use:enhance={notify}
				class="mt-5 grid gap-4 border-t border-border pt-5 sm:grid-cols-[1fr_1fr_auto] sm:items-end"
			>
				<Field label="Role" for="assign-role">
					<Select
						id="assign-role"
						name="roleId"
						required
						placeholder="Choose a role"
						bind:value={roleId}
						options={data.roles.map((r) => ({ value: r.id, label: r.name }))}
					/>
				</Field>
				<Field label="Organization" for="assign-org">
					<Select
						id="assign-org"
						name="orgId"
						required
						placeholder="Choose an organization"
						bind:value={orgId}
						options={data.orgs.map((o) => ({
							value: o.id,
							label: `${'— '.repeat(o.depth - 1)}${o.name}`
						}))}
					/>
				</Field>
				<Button type="submit" variant="primary">Assign</Button>
				<label class="flex items-center gap-2 text-sm text-fg-muted sm:col-span-3">
					<input type="checkbox" name="inherit" checked class="size-4 accent-accent" />
					Also applies to sub-organizations
				</label>
			</form>
		{/if}
	</Card>

	{#if data.effective}
		<Card
			title="Effective Permissions"
			description="What this person can do at an organization, and which roles give it."
		>
			<form method="GET" class="mb-4 flex items-end gap-2" data-sveltekit-keepfocus>
				<Field label="At organization" for="effectiveOrg">
					<Select
						id="effectiveOrg"
						name="org"
						value={data.effectiveOrg ?? data.orgs.find((o) => o.parentId === null)?.id ?? ''}
						options={data.orgs.map((o) => ({
							value: o.id,
							label: `${'— '.repeat(o.depth - 1)}${o.name}`
						}))}
					/>
				</Field>
				<Button type="submit">Show</Button>
			</form>
			<ul class="flex flex-col divide-y divide-border">
				{#each data.effective as p (p.key)}
					<li
						class="flex items-start justify-between gap-4 py-2 first:pt-0 last:pb-0"
						data-testid="perm-{p.key}"
					>
						<div class="min-w-0">
							<p class="text-sm {p.allowed ? 'text-fg' : 'text-fg-subtle'}">{p.description}</p>
							{#if p.allowed}
								<p class="mt-0.5 text-xs text-fg-muted">
									{p.via
										.map(
											(v) =>
												`${v.roleName} at ${v.orgName}${v.inherit ? ' (and below)' : ''}${v.teamName ? ` via team ${v.teamName}` : ''}`
										)
										.join(' · ')}
								</p>
							{/if}
						</div>
						<Badge tone={p.allowed ? 'success' : 'neutral'}>{p.allowed ? 'Allowed' : 'No'}</Badge>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

<Dialog bind:open={renaming} title="Edit Name" description={data.person.email}>
	<form method="POST" action="?/rename" use:enhance={notify} class="flex flex-col gap-4">
		<Field
			label="Name"
			for="displayName"
			hint="Shown across Huxley. If single sign-on or SCIM manages this user, it may set it back."
		>
			<Input
				id="displayName"
				name="displayName"
				required
				maxlength={200}
				autocomplete="off"
				value={data.person.displayName}
			/>
		</Field>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (renaming = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>

{#if canImpersonate}
	<ImpersonateDialog
		bind:open={impersonating}
		target={{ userId: data.person.id }}
		name={data.person.displayName}
	/>
{/if}

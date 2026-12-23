<!-- Settings → Single Sign-On: who must add a Huxley passkey when their identity provider doesn't report multi-factor sign-in (ADR-124). -->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Badge, Button, Card, Field, Select, toast } from '@usehuxley/ui';
	import type { PageData } from './$types';

	let { data }: { data: Pick<PageData, 'policy' | 'roles' | 'orgs'> } = $props();

	let root = $derived(data.orgs.find((o) => o.parentId === null));
	let requiredRoles = $derived(new Set(data.policy.roleIds));
	let requiredOrgs = $derived(data.policy.orgs.filter((o) => !o.isRoot));
	let otherOrgs = $derived(
		data.orgs.filter((o) => o.parentId !== null && !requiredOrgs.some((r) => r.id === o.id))
	);
	let orgToAdd = $state('');

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update();
			orgToAdd = '';
			const message = String(
				(result.type === 'success' || result.type === 'failure') && result.data?.policyMessage
					? result.data.policyMessage
					: 'Saved'
			);
			toast.push({ title: message, tone: result.type === 'success' ? 'success' : 'danger' });
		};
	};
</script>

<section class="flex flex-col gap-6" aria-labelledby="mfa-requirements">
	<div class="flex flex-col gap-1">
		<h2 id="mfa-requirements" class="text-base font-semibold text-fg">MFA Requirements</h2>
		<p class="text-sm text-fg-muted">
			Signing in with a password always needs a passkey. These requirements are for people who sign
			in with single sign-on: when their identity provider doesn't report multi-factor sign-in, they
			must add a passkey in Huxley, and can only do that until they have. That includes you, if you
			turn on a requirement that covers you.
		</p>
	</div>

	<Card
		title="Require Multi-Factor Sign-In for Everyone"
		description="Single sign-on without the identity provider's multi-factor needs a passkey too."
	>
		{#snippet actions()}
			<Badge tone={data.policy.everyone ? 'success' : 'neutral'}>
				{data.policy.everyone ? 'Required' : 'Not required'}
			</Badge>
		{/snippet}
		{#if root}
			<form method="POST" action="?/setOrg" use:enhance={notify}>
				<input type="hidden" name="id" value={root.id} />
				<input type="hidden" name="required" value={String(!data.policy.everyone)} />
				<Button type="submit" variant={data.policy.everyone ? 'secondary' : 'primary'}>
					{data.policy.everyone ? 'Stop Requiring for Everyone' : 'Require for Everyone'}
				</Button>
			</form>
		{/if}
	</Card>

	<Card title="By Role" description="Everyone holding the role, at any organization.">
		<ul class="flex flex-col divide-y divide-border">
			{#each data.roles as role (role.id)}
				{@const required = requiredRoles.has(role.id)}
				<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
					<div class="min-w-0">
						<p class="flex items-center gap-2 text-sm font-medium text-fg">
							{role.name}
							{#if required}<Badge tone="success">Required</Badge>{/if}
						</p>
						<p class="mt-0.5 text-sm text-fg-muted">{role.description}</p>
					</div>
					<form method="POST" action="?/setRole" use:enhance={notify}>
						<input type="hidden" name="id" value={role.id} />
						<input type="hidden" name="required" value={String(!required)} />
						<Button
							type="submit"
							size="sm"
							aria-label="{required ? 'Stop requiring' : 'Require'} for {role.name}"
						>
							{required ? 'Stop Requiring' : 'Require'}
						</Button>
					</form>
				</li>
			{/each}
		</ul>
	</Card>

	<Card
		title="By Organization"
		description="Everyone who can reach the organization: assigned at it or below it, or above it with access to sub-organizations."
	>
		<div class="flex flex-col gap-4">
			{#if requiredOrgs.length > 0}
				<ul class="flex flex-col divide-y divide-border">
					{#each requiredOrgs as org (org.id)}
						<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
							<p class="text-sm font-medium text-fg">{org.name}</p>
							<form method="POST" action="?/setOrg" use:enhance={notify}>
								<input type="hidden" name="id" value={org.id} />
								<input type="hidden" name="required" value="false" />
								<Button type="submit" size="sm" aria-label="Stop requiring for {org.name}">
									Stop Requiring
								</Button>
							</form>
						</li>
					{/each}
				</ul>
			{:else}
				<p class="text-sm text-fg-muted">No organization-specific requirements.</p>
			{/if}
			{#if otherOrgs.length > 0}
				<form method="POST" action="?/setOrg" class="flex items-end gap-2" use:enhance={notify}>
					<input type="hidden" name="required" value="true" />
					<Field label="Organization" for="orgToAdd">
						<Select
							id="orgToAdd"
							name="id"
							bind:value={orgToAdd}
							required
							placeholder="Choose…"
							options={otherOrgs.map((o) => ({ value: o.id, label: o.name }))}
						/>
					</Field>
					<Button type="submit" variant="primary" disabled={!orgToAdd}>Require</Button>
				</form>
			{/if}
		</div>
	</Card>
</section>

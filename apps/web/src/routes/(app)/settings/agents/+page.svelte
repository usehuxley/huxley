<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input, Select } from '@usehuxley/ui';
	import { MonitorSmartphone } from '@lucide/svelte';
	import EnrolApprover from '#lib/agents/EnrolApprover.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const when = (v: string | null | undefined) => (v ? new Date(v).toLocaleString() : 'never');
	const orgName = (id: string) =>
		data.orgs.find((o) => o.id === id)?.name ?? 'another organization';
	const STATUS_TONE = {
		pending: 'warning',
		active: 'success',
		quarantined: 'danger',
		revoked: 'neutral'
	} as const;
	const CEILINGS = [
		{ value: 'inventory', label: 'Inventory only: no code can run on the device' },
		{ value: 'scripts', label: 'Approved scripts' },
		{ value: 'scripts+adhoc', label: 'Approved scripts and passkey-approved ad-hoc scripts' }
	];

	// The ceiling is chosen for each install, on purpose: it lives in the
	// device's own config, where Huxley can't raise it.
	let ceiling = $state('');
	const created = $derived(form && 'created' in form ? form.created : null);
	const config = $derived(
		created && ceiling
			? [
					`gateway = "${created.gatewayAddress}"`,
					`server_name = "${created.gatewayServerName}"`,
					`enrollment_token = "${created.secret}"`,
					`ceiling = "${ceiling}"`,
					...(created.rootKey ? [`root_key = "${created.rootKey}"`] : []),
					`ca_pem = """`,
					created.caPem.trimEnd(),
					`"""`
				].join('\n')
			: ''
	);
	const needsAction = $derived(
		data.devices.filter((d) => d.status === 'pending' || d.status === 'quarantined')
	);
</script>

<svelte:head>
	<title>Huxley agent · Settings · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header>
		<h2 class="text-xl font-semibold text-fg">Huxley agent</h2>
		<p class="mt-1 text-sm text-fg-muted">
			Devices with the agent connect to the agent gateway with their own certificate. New devices
			wait here for approval, unless their token approves them.
		</p>
		{#if data.enabled && (data.user.grantedPermissions.includes('agent:run') || data.user.grantedPermissions.includes('agent:approve'))}
			<p class="mt-2 text-sm">
				<a
					class="font-semibold text-accent hover:underline"
					href={resolve('/(app)/settings/agents/adhoc')}
				>
					Ad-hoc scripts
				</a>
			</p>
		{/if}
	</header>

	{#if !data.enabled}
		<Card title="The agent is off">
			<p class="text-sm text-fg-muted">
				Set <code>agents.enabled</code> and run the agent gateway to use it. See the
				<a class="underline" href="https://docs.usehuxley.io/agents">agent documentation</a>.
			</p>
		</Card>
	{:else}
		{#if form && 'message' in form && form.message}
			<p class="text-sm text-fg" role="status">{form.message}</p>
		{/if}

		<Card title="Devices">
			{#if data.devices.length === 0}
				<EmptyState title="No devices yet" description="Create an enrolment token below.">
					{#snippet icon()}<MonitorSmartphone size={20} />{/snippet}
				</EmptyState>
			{:else}
				{#if needsAction.length}
					<p class="mb-3 text-sm text-fg">
						{needsAction.length} waiting for a decision.
					</p>
				{/if}
				<ul class="flex flex-col divide-y divide-border" aria-label="Devices">
					{#each data.devices as device (device.id)}
						<li class="flex flex-wrap items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
							<div class="min-w-0 text-sm">
								<p class="font-medium text-fg">
									{device.hostname}
									<Badge tone={STATUS_TONE[device.status]}>{device.status}</Badge>
								</p>
								<p class="text-xs text-fg-muted">
									{orgName(device.orgId)} · {device.os}{#if device.osVersion}&nbsp;{device.osVersion}{/if}
									· last seen {when(device.lastSeenAt)}
									{#if device.agentVersion}· agent {device.agentVersion}{/if}
									{#if device.ceiling}· ceiling {device.ceiling}{/if}
								</p>
								{#if device.assetId}
									<p class="text-xs">
										<a
											class="text-accent underline"
											href={resolve('/(app)/assets/[id]', { id: device.assetId })}
										>
											Asset and inventory
										</a>
									</p>
								{/if}
								{#if device.statusReason}
									<p class="text-xs text-fg-muted">{device.statusReason}</p>
								{/if}
							</div>
							{#if device.status !== 'revoked'}
								<div class="flex items-center gap-2">
									{#if device.status !== 'active'}
										<form method="POST" action="?/approve" use:enhance>
											<input type="hidden" name="id" value={device.id} />
											<Button type="submit" size="sm">Approve</Button>
										</form>
									{/if}
									<form method="POST" action="?/revoke" use:enhance>
										<input type="hidden" name="id" value={device.id} />
										<Button type="submit" variant="danger" size="sm">Revoke</Button>
									</form>
								</div>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
		</Card>

		<Card
			title="Enrolment tokens"
			description="A token lets devices join one organization. Devices wait for approval unless the token approves them."
		>
			{#if data.tokens.length}
				<ul class="mb-4 flex flex-col divide-y divide-border" aria-label="Enrolment tokens">
					{#each data.tokens as token (token.id)}
						<li class="flex items-center justify-between gap-4 py-2 text-sm">
							<div class="min-w-0">
								<p class="font-medium text-fg">
									{token.name}
									{#if token.revokedAt}<Badge tone="neutral">Revoked</Badge>{/if}
								</p>
								<p class="text-xs text-fg-muted">
									{orgName(token.orgId)} · used {token.uses} of {token.maxUses} · expires {when(
										token.expiresAt
									)}
									{#if token.autoApproveMax}· approves the first {token.autoApproveMax}{#if token.hostnamePattern}&nbsp;matching
											{token.hostnamePattern}{/if}{/if}
								</p>
							</div>
							{#if !token.revokedAt}
								<form method="POST" action="?/revokeToken" use:enhance>
									<input type="hidden" name="id" value={token.id} />
									<Button type="submit" variant="secondary" size="sm">Revoke</Button>
								</form>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}

			{#if created}
				<div class="flex flex-col gap-3 text-sm" role="status">
					<p class="text-fg">
						Token <strong>{created.token.name}</strong>, shown once:
					</p>
					<pre
						class="overflow-x-auto rounded-control bg-surface-sunken p-2 font-mono text-xs"
						data-testid="agent-token">{created.secret}</pre>
					<Field
						label="Capability ceiling for these installs"
						for="agent-ceiling"
						hint="Set on the device. Huxley can lower it later, but only an administrator on the device can raise it."
					>
						<Select
							id="agent-ceiling"
							bind:value={ceiling}
							options={[{ value: '', label: 'Choose…' }, ...CEILINGS]}
						/>
					</Field>
					{#if config}
						<p class="text-fg-muted">
							The agent's config: <code>/etc/huxley-agent/agent.toml</code> on Linux and macOS,
							<code>huxley-agent.toml</code> next to the MSI on Windows.
						</p>
						<pre
							class="overflow-x-auto rounded-control bg-surface-sunken p-2 font-mono text-xs"
							data-testid="agent-config">{config}</pre>
					{/if}
				</div>
			{:else}
				<form method="POST" action="?/createToken" use:enhance class="grid gap-4 md:grid-cols-2">
					<Field label="Organization" for="token-org">
						<Select
							id="token-org"
							name="orgId"
							required
							options={data.orgs.map((o) => ({ value: o.id, label: o.name }))}
						/>
					</Field>
					<Field label="Name" for="token-name" hint="e.g. Acme laptops">
						<Input id="token-name" name="name" required maxlength={200} />
					</Field>
					<Field label="Expires after (days)" for="token-days">
						<Input id="token-days" name="expiresInDays" type="number" min={1} max={365} value="7" />
					</Field>
					<Field label="Devices it can enrol" for="token-uses">
						<Input id="token-uses" name="maxUses" type="number" min={1} max={100000} value="10" />
					</Field>
					<Field
						label="Approve the first … devices automatically"
						for="token-auto"
						hint="Leave empty to approve every device yourself."
					>
						<Input id="token-auto" name="autoApproveMax" type="number" min={0} />
					</Field>
					<Field
						label="Only hostnames matching"
						for="token-pattern"
						hint="For automatic approval, e.g. ACME-*"
					>
						<Input id="token-pattern" name="hostnamePattern" maxlength={200} />
					</Field>
					<div class="md:col-span-2">
						<Button type="submit">Create token</Button>
					</div>
				</form>
			{/if}
		</Card>
		{#each data.approvers as provider (provider.orgId)}
			<Card
				title="Approvers · {provider.name}"
				description="People whose passkey approvals devices accept, once the org root's policy lists them. Each approval is signed twice: by the passkey and by a post-quantum key the passkey unlocks."
			>
				{#if provider.approvers.length}
					<ul class="divide-y divide-border">
						{#each provider.approvers as approver (approver.id)}
							<li class="flex flex-wrap items-center justify-between gap-3 py-2.5">
								<div class="min-w-0">
									<p class="font-medium text-fg">
										{approver.name}
										{#if approver.revokedAt}<Badge tone="neutral">Revoked</Badge>
										{:else if approver.inPolicy}<Badge tone="success">In the policy</Badge>
										{:else}<Badge tone="warning">Waiting for the next signed policy</Badge>{/if}
									</p>
									<p class="font-mono text-xs break-all text-fg-subtle">{approver.fingerprint}</p>
								</div>
								{#if !approver.revokedAt && (approver.userId === data.user.id || data.user.grantedPermissions.includes('agent:manage'))}
									<form method="POST" action="?/revokeApprover" use:enhance>
										<input type="hidden" name="id" value={approver.id} />
										<Button type="submit" variant="secondary" size="sm">Revoke</Button>
									</form>
								{/if}
							</li>
						{/each}
					</ul>
				{:else}
					<p class="text-sm text-fg-muted">No approvers yet.</p>
				{/if}
				{#if data.user.grantedPermissions.includes('agent:approve')}
					<EnrolApprover orgId={provider.orgId} />
				{/if}
				{#if provider.rules}
					<form
						method="POST"
						action="?/setRules"
						use:enhance
						class="mt-4 flex flex-wrap items-center gap-3 border-t border-border pt-4 text-sm"
					>
						<input type="hidden" name="orgId" value={provider.orgId} />
						<label class="flex items-center gap-2 text-fg">
							<input type="checkbox" name="adhocEnabled" checked={provider.rules.adhocEnabled} />
							Allow ad-hoc scripts, approved with a passkey per run
						</label>
						<label class="flex items-center gap-2 text-fg">
							<input type="checkbox" name="cliOnlyAdhoc" checked={provider.rules.cliOnlyAdhoc} />
							Ad-hoc runs need approvals from the CLI (<code>huxley agent approve</code>)
						</label>
						{#if data.scripts.length}
							<fieldset class="flex w-full flex-col gap-1">
								<legend class="text-fg">Scripts that need approvals from the CLI</legend>
								<div class="flex max-h-40 flex-col gap-1 overflow-y-auto">
									{#each data.scripts as script (script.id)}
										<label class="flex items-center gap-2 text-fg-muted">
											<input
												type="checkbox"
												name="cliOnlyScripts"
												value={script.id}
												checked={(provider.rules.cliOnlyScripts ?? []).includes(script.id)}
											/>
											{script.name}
											<span class="text-xs text-fg-subtle">{orgName(script.orgId)}</span>
										</label>
									{/each}
								</div>
							</fieldset>
						{/if}
						<Button type="submit" variant="secondary" size="sm">Save for the next policy</Button>
						<p class="w-full text-xs text-fg-subtle">
							This changes the draft only. Devices follow once the org root signs a policy that says
							so. Ad-hoc scripts also need devices installed with the <code>scripts+adhoc</code>
							ceiling, where the client hasn't turned them off. CLI approvals are made with a security
							key, at an origin a browser can't produce.
						</p>
					</form>
				{/if}
			</Card>
		{/each}
	{/if}
</div>

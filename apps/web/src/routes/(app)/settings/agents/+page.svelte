<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import EnrolApprover from '#lib/agents/EnrolApprover.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const when = (v: string | null | undefined) => (v ? new Date(v).toLocaleString() : 'never');
	const orgName = (id: string) =>
		data.orgs.find((o) => o.id === id)?.name ?? 'another organization';
	const CEILINGS = [
		{ value: 'inventory', label: 'Inventory only: no code can run on the device' },
		{ value: 'scripts', label: 'Approved scripts' },
		{ value: 'scripts+adhoc', label: 'Approved scripts and passkey-approved ad-hoc scripts' }
	];

	// The ceiling is chosen for each install, on purpose: it lives in the
	// device's own config, where Huxley can't raise it.
	let ceiling = $state('');
	const created = $derived(form && 'created' in form ? form.created : null);
	// Optional relays for the install config (ADR-138).
	let relays = $state('');
	const relayList = $derived(
		relays
			.split(/[\s,]+/)
			.map((r) => r.trim())
			.filter((r) => r !== '')
	);
	const config = $derived(
		created && ceiling
			? [
					`gateway = "${created.gatewayAddress}"`,
					`server_name = "${created.gatewayServerName}"`,
					`enrollment_token = "${created.secret}"`,
					`ceiling = "${ceiling}"`,
					...(created.rootKey ? [`root_key = "${created.rootKey}"`] : []),
					...(relayList.length
						? [`relays = [${relayList.map((r) => JSON.stringify(r)).join(', ')}]`]
						: []),
					`ca_pem = """`,
					created.caPem.trimEnd(),
					`"""`
				].join('\n')
			: ''
	);
	const canManage = $derived(data.user.grantedPermissions.includes('agent:manage'));
	const CUSTODY = [
		{ value: 'offline', label: 'Offline, on hardware security keys (recommended)' },
		{ value: 'kms', label: 'In a key service (KMS), under its own identity' }
	];
	const custodyLabel = (c: string) =>
		c === 'kms' ? 'In a key service (KMS)' : 'Offline, on hardware security keys';
	const policyHref = (orgId: string) =>
		`${resolve('/(app)/settings/agents/policy')}?${new URLSearchParams({ orgId })}`;
	// Relay lists pushed to each client's devices (sc-249), or to the
	// devices at one of its sites (sc-288), which then get the site's.
	let listTarget = $state('');
	const listFor = (orgId: string) => data.relayLists.find((l) => l.orgId === orgId);
	const lists = $derived([
		...data.relayLists.map((l) => ({
			key: `org:${l.orgId}`,
			name: orgName(l.orgId),
			site: null as string | null,
			orgId: l.orgId,
			siteId: '',
			relays: l.relays,
			changedAt: l.changedAt
		})),
		...data.siteRelayLists.map((l) => ({
			key: `site:${l.siteId}`,
			name: orgName(l.orgId),
			site: l.siteName,
			orgId: '',
			siteId: l.siteId,
			relays: l.relays,
			changedAt: l.changedAt
		}))
	]);
	const listTargets = $derived([
		...data.orgs
			.filter((o) => !listFor(o.id))
			.map((o) => ({ value: `org:${o.id}`, label: o.name })),
		...data.sites
			.filter((s) => !data.siteRelayLists.some((l) => l.siteId === s.siteId))
			.map((s) => ({
				value: `site:${s.siteId}`,
				label: `${orgName(s.orgId)} · ${s.name} (${plural(s.devices, 'device', 'devices')})`
			}))
	]);
	const needsAction = $derived(
		data.devices.filter((d) => d.status === 'pending' || d.status === 'quarantined')
	);

	// A relay that hasn't reported for 10 minutes counts as offline, like
	// a device.
	const relayState = (r: (typeof data.relays)[number]) => {
		if (r.deviceStatus !== 'active')
			return { label: 'Device Not Active', tone: 'warning' as const };
		if (!r.enabled) return { label: 'Switched Off', tone: 'neutral' as const };
		if (Date.now() - new Date(r.lastSeenAt).getTime() > 10 * 60 * 1000)
			return { label: 'Offline', tone: 'danger' as const };
		// Checking in, but its relay service isn't running or can't listen.
		if (!r.listening) return { label: 'Not Listening', tone: 'danger' as const };
		return { label: 'Forwarding', tone: 'success' as const };
	};
	const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

	// Tunnels through devices, for databases (ADR-151) and GraphQL APIs
	// (ADR-162). Only a device's own config turns them on; Huxley can
	// switch them off.
	const tunnelState = (t: (typeof data.tunnels)[number]) => {
		if (!t.enabled) return { label: 'Switched Off', tone: 'neutral' as const };
		if (!t.connected) return { label: 'Offline', tone: 'danger' as const };
		if (!t.allowsAny) return { label: 'Nothing Allowed', tone: 'warning' as const };
		return { label: 'Ready', tone: 'success' as const };
	};
	// A device serves only its own organization's steps, unless shared with
	// organizations below it.
	const below = (orgId: string) => {
		const found: { id: string; name: string }[] = [];
		const walk = (parent: string) => {
			for (const o of data.orgs.filter((x) => x.parentId === parent)) {
				found.push(o);
				walk(o.id);
			}
		};
		walk(orgId);
		return found;
	};
	// Pushed allowlists are signed offline by the provider's root.
	let allowlistTarget = $state('');
	const allowlistTargets = $derived(
		data.orgs
			.filter((o) => !data.tunnelAllowlists.some((l) => l.orgId === o.id))
			.map((o) => ({ value: o.id, label: o.name }))
	);
	const allowlistHref = (orgId: string) =>
		`${resolve('/(app)/settings/agents/tunnel-allowlist')}?${new URLSearchParams({ orgId })}`;
	const draftEntries = (draft: unknown): string[] | null => {
		const allow = (draft as { allow?: string[] | null } | null)?.allow;
		return Array.isArray(allow) ? allow : null;
	};
</script>

<PageTitle title="Huxley Agent · Settings" />

<div class="flex flex-col gap-6">
	<header>
		<h2 class="text-xl font-semibold text-fg">Huxley Agent</h2>
		<p class="mt-1 text-sm text-fg-muted">
			Devices with the agent connect to the agent gateway with their own certificate. New devices
			wait for approval under Engine → Endpoints, unless their token approves them.
		</p>
		{#if data.enabled && (data.user.grantedPermissions.includes('agent:run') || data.user.grantedPermissions.includes('agent:approve'))}
			<p class="mt-2 text-sm">
				<a
					class="font-semibold text-accent hover:underline"
					href={resolve('/(app)/settings/agents/adhoc')}
				>
					Ad-Hoc Scripts
				</a>
				·
				<a
					class="font-semibold text-accent hover:underline"
					href={resolve('/(app)/settings/agents/bindings')}
				>
					Secret Bindings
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
			<p class="text-sm text-fg-muted">
				{data.devices.length}
				{data.devices.length === 1 ? 'device' : 'devices'} enrolled{#if needsAction.length}, <strong
						class="text-fg"
					>
						{needsAction.length} waiting for a decision
					</strong>{/if}.
				<a class="font-semibold text-accent hover:underline" href={resolve('/(app)/endpoints')}>
					See them under Engine → Endpoints
				</a>
			</p>
		</Card>

		<Card
			title="Relays"
			description="Devices that pass other devices' connections on to the gateway, for sites without internet access. They can't read or change what they pass on."
		>
			{#if data.relays.length}
				<ul class="flex flex-col divide-y divide-border" aria-label="Relays">
					{#each data.relays as relay (relay.deviceId)}
						{@const shown = relayState(relay)}
						<li class="flex flex-wrap items-center justify-between gap-3 py-2.5 text-sm">
							<div class="min-w-0">
								<p class="font-medium text-fg">
									<a
										class="hover:underline"
										href={resolve('/(app)/endpoints/[id]', { id: relay.deviceId })}
									>
										{relay.hostname}
									</a>
									<Badge tone={shown.tone}>{shown.label}</Badge>
								</p>
								<p class="text-xs text-fg-muted">
									{orgName(relay.orgId)} · listens on <code>{relay.listen}</code> ·
									{plural(relay.agents, 'device', 'devices')} through it · last seen {when(
										relay.lastSeenAt
									)}
								</p>
								<p class="text-xs text-fg-subtle">
									{plural(relay.activeConnections, 'connection', 'connections')} open of {relay.maxConnections}
									· {relay.acceptedConnections} accepted, {relay.refusedConnections} refused since it
									started
								</p>
							</div>
							{#if canManage}
								<form method="POST" action="?/setRelay" use:enhance>
									<input type="hidden" name="id" value={relay.deviceId} />
									<input type="hidden" name="enabled" value={relay.enabled ? 'false' : 'true'} />
									<Button type="submit" variant="secondary" size="sm">
										{relay.enabled ? 'Switch Off' : 'Switch On'}
									</Button>
								</form>
							{/if}
						</li>
					{/each}
				</ul>
			{:else}
				<p class="text-sm text-fg-muted">
					No relays yet. A device becomes a relay when its own config file has a <code>
						[relay]
					</code>
					section: Huxley can switch a relay off, but can't make one.
					<a
						class="underline"
						href="https://docs.usehuxley.io/agents#devices-without-internet-access-relays"
					>
						How to set one up
					</a>
				</p>
			{/if}
		</Card>

		<Card
			title="Relay Lists"
			description="Relays a client's devices try after the ones in their own config file, so you can point a site at its relay without touching each device. A list for a site goes to the devices whose asset is at that site, in place of the client's list. A device's own relays come first, and a device whose config says pushed_relays = false ignores the list."
		>
			{#if lists.length}
				<ul class="flex flex-col divide-y divide-border" aria-label="Relay lists">
					{#each lists as list (list.key)}
						<li class="flex flex-col gap-2 py-2.5 text-sm">
							<p class="font-medium text-fg">
								{list.name}{#if list.site}&nbsp;· {list.site}
									<Badge tone="neutral">Site</Badge>{/if}
							</p>
							{#if canManage}
								<form
									method="POST"
									action="?/setRelayList"
									use:enhance
									class="flex flex-wrap items-end gap-2"
								>
									<input type="hidden" name="orgId" value={list.orgId} />
									<input type="hidden" name="siteId" value={list.siteId} />
									<Field label="Relays" for="relay-list-{list.key}" hint="host:port, in order">
										<Input
											id="relay-list-{list.key}"
											name="relays"
											value={list.relays.join(', ')}
											required
										/>
									</Field>
									<Button type="submit" variant="secondary" size="sm">Save</Button>
									<Button
										type="submit"
										variant="secondary"
										size="sm"
										formaction="?/removeRelayList"
									>
										Remove
									</Button>
								</form>
							{:else}
								<p class="text-xs text-fg-muted">
									{#each list.relays as r, i (r)}{i ? ', ' : ''}<code>{r}</code>{/each}
								</p>
							{/if}
							<p class="text-xs text-fg-subtle">Changed {when(list.changedAt)}</p>
						</li>
					{/each}
				</ul>
			{:else}
				<p class="text-sm text-fg-muted">
					No relay lists. Devices use the relays in their own config.
				</p>
			{/if}
			{#if canManage && listTargets.length}
				<form
					method="POST"
					action="?/setRelayList"
					use:enhance
					class="mt-3 flex flex-wrap items-end gap-2"
				>
					<Field
						label="Applies To"
						for="relay-list-org"
						hint="A client, or one of its sites with devices"
					>
						<Select
							id="relay-list-org"
							name="target"
							required
							bind:value={listTarget}
							options={[{ value: '', label: 'Choose…' }, ...listTargets]}
						/>
					</Field>
					<Field label="Relays" for="relay-list-new" hint="e.g. 10.0.0.5:8445, 10.0.0.6:8445">
						<Input id="relay-list-new" name="relays" required />
					</Field>
					<Button type="submit" size="sm" disabled={!listTarget}>Add Relay List</Button>
				</form>
			{/if}
		</Card>

		<Card
			title="Tunnels"
			description="Devices that open connections on their own network for database and GraphQL API steps. Only a device's own config turns tunnels on and lists what they may reach; Huxley can switch them off."
		>
			{#if data.tunnels.length}
				<ul class="flex flex-col divide-y divide-border" aria-label="Tunnels">
					{#each data.tunnels as t (t.deviceId)}
						{@const shown = tunnelState(t)}
						{@const candidates = below(t.orgId)}
						<li class="flex flex-wrap items-center justify-between gap-3 py-2.5 text-sm">
							<div class="min-w-0">
								<p class="font-medium text-fg">
									<a
										class="hover:underline"
										href={resolve('/(app)/endpoints/[id]', { id: t.deviceId })}
									>
										{t.hostname}
									</a>
									<Badge tone={shown.tone}>{shown.label}</Badge>
								</p>
								<p class="text-xs text-fg-muted">
									{orgName(t.orgId)} · <code>agent:{t.deviceId}</code> · {plural(
										t.localEntries,
										'entry',
										'entries'
									)} in its config{#if t.pushedVersion}&nbsp;· pushed allowlist version {t.pushedVersion}
										({plural(t.pushedEntries, 'entry', 'entries')}){/if}
								</p>
								<p class="text-xs text-fg-subtle">
									{t.openTunnels} open of {t.maxTunnels}{#if t.halfClosedTunnels}&nbsp;({t.halfClosedTunnels}
										half-closed){/if} · {t.opened} opened, {t.refused} refused since the agent started
									· last seen {when(t.lastSeenAt)}
								</p>
								<p class="text-xs text-fg-muted">
									{#if t.sharedWith.length}
										Also used by: {t.sharedWith.map(orgName).join(', ')}
									{:else}
										Used only by {orgName(t.orgId)}
									{/if}
								</p>
								{#if canManage && candidates.length}
									<details class="mt-1 text-xs">
										<summary class="cursor-pointer text-fg-muted">Sharing</summary>
										<form
											method="POST"
											action="?/setTunnelShares"
											use:enhance
											class="mt-2 flex flex-col gap-1.5"
										>
											<input type="hidden" name="id" value={t.deviceId} />
											<p class="text-fg-muted">
												Organizations below {orgName(t.orgId)} whose database and GraphQL API steps may
												use this device. The device checks it too, once your signing root signs the next
												allowlist.
											</p>
											{#each candidates as o (o.id)}
												<label class="flex items-center gap-2">
													<input
														type="checkbox"
														name="orgId"
														value={o.id}
														checked={t.sharedWith.includes(o.id)}
													/>
													{o.name}
												</label>
											{/each}
											<div>
												<Button type="submit" variant="secondary" size="sm">Save Sharing</Button>
											</div>
										</form>
									</details>
								{/if}
							</div>
							{#if canManage}
								<form method="POST" action="?/setTunnels" use:enhance>
									<input type="hidden" name="id" value={t.deviceId} />
									<input type="hidden" name="enabled" value={t.enabled ? 'false' : 'true'} />
									<Button type="submit" variant="secondary" size="sm">
										{t.enabled ? 'Switch Off' : 'Switch On'}
									</Button>
								</form>
							{/if}
						</li>
					{/each}
				</ul>
			{:else}
				<p class="text-sm text-fg-muted">
					No devices with tunnels. A device opens tunnels only when its own config file has a
					<code>[tunnels]</code> section listing what it may reach.
					<a
						class="underline"
						href="https://docs.usehuxley.io/agents#databases-on-a-clients-network-tunnels"
					>
						How to set one up
					</a>
				</p>
			{/if}
		</Card>

		<Card
			title="Tunnel Allowlists"
			description="Allowlists pushed to a client's devices, signed offline by your signing root. A device opens a tunnel only to targets in both its own list and the pushed one, so a pushed list can narrow what the device allows but never add to it."
		>
			{#if data.tunnelAllowlists.length}
				<ul class="flex flex-col divide-y divide-border" aria-label="Tunnel allowlists">
					{#each data.tunnelAllowlists as list (list.orgId)}
						{@const draft = draftEntries(list.draft)}
						<li class="flex flex-col gap-2 py-2.5 text-sm">
							<p class="font-medium text-fg">
								{orgName(list.orgId)}
								{#if list.signedPresent}
									<Badge tone="success">Version {list.version}</Badge>
								{:else}
									<Badge tone="neutral">Not Signed Yet</Badge>
								{/if}
								{#if list.draft}<Badge tone="warning">Draft Waiting for Signing</Badge>{/if}
							</p>
							<p class="text-xs text-fg-muted">
								{#if list.signedPresent && list.allow}
									Devices get: {#each list.allow as e, i (e)}{i ? ', ' : ''}<code>{e}</code>{/each}
								{:else if list.signedPresent}
									Lifted: devices follow their own list.
								{:else}
									Devices follow their own list until a signed list is uploaded.
								{/if}
							</p>
							{#if list.draft}
								<p class="text-xs text-fg-muted">
									Draft:
									{#if draft}{#each draft as e, i (e)}{i ? ', ' : ''}<code>
												{e}
											</code>{/each}{:else}lift the list{/if}
								</p>
							{/if}
							{#if canManage}
								<form
									method="POST"
									action="?/draftTunnelAllowlist"
									use:enhance
									class="flex flex-wrap items-end gap-2"
								>
									<input type="hidden" name="orgId" value={list.orgId} />
									<Field
										label="Entries"
										for="tunnel-allow-{list.orgId}"
										hint="name:port, ip:port or cidr:port; empty lifts the list"
									>
										<Input
											id="tunnel-allow-{list.orgId}"
											name="allow"
											value={(draft ?? list.allow ?? []).join(', ')}
										/>
									</Field>
									<Button type="submit" variant="secondary" size="sm">Save Draft</Button>
									{#if list.draft}
										<Button
											href={allowlistHref(list.orgId)}
											size="sm"
											variant="secondary"
											data-sveltekit-reload
										>
											Download for Signing
										</Button>
									{/if}
								</form>
							{/if}
							<p class="text-xs text-fg-subtle">
								Drafted {when(list.draftedAt)} · uploaded {when(list.uploadedAt)}
							</p>
						</li>
					{/each}
				</ul>
			{:else}
				<p class="text-sm text-fg-muted">
					No pushed allowlists. Devices use the allowlist in their own config.
				</p>
			{/if}
			{#if canManage}
				{#if allowlistTargets.length}
					<form
						method="POST"
						action="?/draftTunnelAllowlist"
						use:enhance
						class="mt-3 flex flex-wrap items-end gap-2"
					>
						<Field label="Applies To" for="tunnel-allow-org">
							<Select
								id="tunnel-allow-org"
								name="orgId"
								required
								bind:value={allowlistTarget}
								options={[{ value: '', label: 'Choose…' }, ...allowlistTargets]}
							/>
						</Field>
						<Field
							label="Entries"
							for="tunnel-allow-new"
							hint="e.g. sql.acme.local:1433, 10.1.2.0/24:5432"
						>
							<Input id="tunnel-allow-new" name="allow" required />
						</Field>
						<Button type="submit" size="sm" disabled={!allowlistTarget}>Add Draft</Button>
					</form>
				{/if}
				<form
					method="POST"
					action="?/uploadTunnelAllowlist"
					enctype="multipart/form-data"
					use:enhance
					class="mt-3 flex flex-wrap items-end gap-2"
				>
					<Field
						label="Signed Allowlist"
						for="tunnel-allow-upload"
						hint="The file huxley-root tunnel-sign wrote"
					>
						<input
							id="tunnel-allow-upload"
							name="allowlist"
							type="file"
							accept="application/json,.json"
							required
							class="text-sm"
						/>
					</Field>
					<Button type="submit" size="sm" variant="secondary">Upload Signed Allowlist</Button>
				</form>
			{/if}
		</Card>

		<Card
			title="Enrolment Tokens"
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
					<Field
						label="Relays (optional)"
						for="agent-relays"
						hint="For devices that can't reach the internet: the relays' address:port, separated by commas. They're tried in order, then the gateway directly."
					>
						<Input id="agent-relays" bind:value={relays} placeholder="10.0.0.5:8445" />
					</Field>
					{#if config}
						<p class="text-fg-muted">
							Save this as the agent's config: <code>/etc/huxley-agent/agent.toml</code> on Linux,
							<code>/Library/Application Support/Huxley Agent/agent.toml</code> on macOS and
							<code>C:\ProgramData\Huxley\Agent\huxley-agent.toml</code> on Windows.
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
						<Button type="submit">Create Token</Button>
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
						<label class="flex items-center gap-2 text-fg">
							<input
								type="checkbox"
								name="discoveryEnabled"
								checked={provider.rules.discoveryEnabled}
							/>
							Allow network discovery (devices scan only the networks their own config allows)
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
						<Button type="submit" variant="secondary" size="sm">Save for the Next Policy</Button>
						<p class="w-full text-xs text-fg-subtle">
							This changes the draft only. Devices follow once the org root signs a policy that says
							so. Ad-hoc scripts also need devices installed with the <code>scripts+adhoc</code>
							ceiling, where the client hasn't turned them off. CLI approvals are made with a security
							key, at an origin a browser can't produce.
						</p>
					</form>
				{/if}
			</Card>
			<Card
				title="Signing Root and Policy · {provider.name}"
				description="The signing root is kept offline and signs the policy devices follow: approvers, dispatch keys and rules. Huxley stores only its public key and the policies it signed."
			>
				{#if provider.root}
					<dl class="grid gap-x-4 gap-y-2 text-sm md:grid-cols-[max-content_1fr]">
						<dt class="text-fg-muted">Fingerprint</dt>
						<dd class="font-mono text-xs break-all text-fg" data-testid="agent-root-fingerprint">
							{provider.root.fingerprint}
						</dd>
						<dt class="text-fg-muted">Kept</dt>
						<dd class="text-fg">{custodyLabel(provider.root.custody)}</dd>
						<dt class="text-fg-muted">Registered</dt>
						<dd class="text-fg">
							{when(provider.root.registeredAt)}{#if provider.root.rotatedAt}, rotated {when(
									provider.root.rotatedAt
								)}{/if}
						</dd>
						{#if provider.policyVersion !== undefined}
							<dt class="text-fg-muted">Signed policy</dt>
							<dd class="text-fg" data-testid="agent-policy-version">
								{provider.policyVersion === null
									? 'None yet: devices can run no scripts'
									: `Version ${provider.policyVersion}`}
							</dd>
						{/if}
					</dl>
					{#if canManage && provider.policyVersion !== undefined}
						<div class="mt-4 flex flex-col gap-3 border-t border-border pt-4 text-sm">
							<p class="text-fg-muted">
								Download the policy, sign it offline with <code>
									huxley-root sign --state policy.json
								</code>, then upload the <code>upload.json</code> it writes. Devices pick up a new policy
								within five minutes.
							</p>
							<div>
								<Button
									href={policyHref(provider.orgId)}
									size="sm"
									variant="secondary"
									data-sveltekit-reload
								>
									Download Policy for Signing
								</Button>
							</div>
							<form
								method="POST"
								action="?/uploadPolicy"
								enctype="multipart/form-data"
								use:enhance
								class="flex flex-wrap items-end gap-3"
							>
								<input type="hidden" name="orgId" value={provider.orgId} />
								<Field label="Signed policy (upload.json)" for="policy-{provider.orgId}">
									<input
										id="policy-{provider.orgId}"
										name="policy"
										type="file"
										accept=".json,application/json"
										required
										class="text-sm text-fg"
									/>
								</Field>
								<Button type="submit" size="sm">Upload Signed Policy</Button>
							</form>
						</div>
					{/if}
				{:else if canManage}
					<form method="POST" action="?/registerRoot" use:enhance class="grid gap-4 md:grid-cols-2">
						<input type="hidden" name="orgId" value={provider.orgId} />
						<Field
							label="Root public key"
							for="root-key-{provider.orgId}"
							hint="As huxley-root init printed it. This works once: changing the root later takes a rotation."
						>
							<Input id="root-key-{provider.orgId}" name="publicKey" required maxlength={20000} />
						</Field>
						<Field label="Where the root is kept" for="root-custody-{provider.orgId}">
							<Select
								id="root-custody-{provider.orgId}"
								name="custody"
								required
								options={CUSTODY}
							/>
						</Field>
						<div class="md:col-span-2">
							<Button type="submit">Register Root</Button>
						</div>
					</form>
				{:else}
					<p class="text-sm text-fg-muted">No signing root yet.</p>
				{/if}
			</Card>
			{#if provider.updates}
				{@const updates = provider.updates}
				<Card
					title="Updates · {provider.name}"
					description="How new agent versions reach this organization's devices. Devices verify every update themselves; these settings only choose which release they're offered."
				>
					{#if updates.versions.length}
						<ul class="mb-4 flex flex-wrap gap-2 text-sm" aria-label="Agent versions">
							{#each updates.versions as v (v.version ?? '')}
								<li>
									<Badge tone="neutral">{v.version ?? 'Unknown'} · {v.devices}</Badge>
								</li>
							{/each}
						</ul>
					{/if}
					{#if canManage}
						<form method="POST" action="?/setUpdates" use:enhance class="grid gap-4 md:grid-cols-3">
							<input type="hidden" name="orgId" value={provider.orgId} />
							<Field
								label="Canary devices (%)"
								for="canary-{provider.orgId}"
								hint="A stable share of devices that gets a new version first."
							>
								<Input
									id="canary-{provider.orgId}"
									name="canaryPercent"
									type="number"
									min={0}
									max={100}
									value={String(updates.settings.canaryPercent)}
								/>
							</Field>
							<Field
								label="Delay for everyone else (hours)"
								for="delay-{provider.orgId}"
								hint="And until a canary reports running it."
							>
								<Input
									id="delay-{provider.orgId}"
									name="delayHours"
									type="number"
									min={0}
									max={720}
									value={String(updates.settings.delayHours)}
								/>
							</Field>
							<Field
								label="Pin to version"
								for="pin-{provider.orgId}"
								hint="Stay at or below it, e.g. 1.2.3. Empty: the newest."
							>
								<Input
									id="pin-{provider.orgId}"
									name="pinnedVersion"
									maxlength={64}
									value={updates.settings.pinnedVersion ?? ''}
								/>
							</Field>
							<label class="flex items-center gap-2 text-sm text-fg md:col-span-3">
								<input type="checkbox" name="paused" checked={updates.settings.paused} />
								Pause Updates
								<span class="text-fg-muted">(no device moves to a new version)</span>
							</label>
							<div class="md:col-span-3">
								<Button type="submit" variant="secondary" size="sm">Save Update Settings</Button>
							</div>
						</form>
					{:else}
						<p class="text-sm text-fg-muted">
							{updates.settings.paused
								? 'Updates are paused.'
								: `${updates.settings.canaryPercent}% of devices first, everyone else after ${updates.settings.delayHours} hours`}{updates
								.settings.pinnedVersion
								? `, pinned to ${updates.settings.pinnedVersion}`
								: ''}.
						</p>
					{/if}
					<p class="mt-3 text-xs text-fg-subtle">
						Updates are offered only when the agent gateway has a release repository (<code>
							agents.gateway.updates_dir
						</code>) and the device has an update root pinned.
					</p>
				</Card>
			{/if}
		{/each}
	{/if}
</div>

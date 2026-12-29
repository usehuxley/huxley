<script lang="ts">
	import { enhance } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import {
		approveStatement,
		enrolApprover,
		type ApprovalTarget,
		type EnrolmentChallenge
	} from '#lib/agent-crypto.ts';
	import { isCancelled, postJson } from '#lib/passkey.ts';
	import { resolve } from '$app/paths';
	import { MonitorSmartphone } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	// A relay's state as the portal shows it (sc-250): on only while its
	// device is active, checking in, and not switched off.
	const RELAY_FRESH_MS = 10 * 60 * 1000;
	function relayState(r: (typeof data.agents.relays)[number]): {
		label: string;
		tone: 'success' | 'warning' | 'danger' | 'neutral';
	} {
		if (!r.enabled) return { label: 'Switched Off', tone: 'neutral' };
		if (r.deviceStatus !== 'active') return { label: 'Not Approved', tone: 'warning' };
		if (Date.now() - new Date(r.lastSeenAt).getTime() > RELAY_FRESH_MS)
			return { label: 'Offline', tone: 'danger' };
		if (!r.listening) return { label: 'Not Listening', tone: 'danger' };
		return { label: 'Online', tone: 'success' };
	}
	let ceiling = $state('');
	let adhoc = $state(true);
	let coApprovals = $state(0);
	$effect(() => {
		ceiling = data.agents.controls.ceiling;
		adhoc = data.agents.controls.adhocEnabled;
		coApprovals = data.agents.controls.coApprovals;
	});

	// Co-approval: the company's approvers enrol and approve with their
	// passkey; it unlocks a post-quantum key made in this browser.
	let approverName = $state('');
	let busy = $state('');
	let problem = $state('');
	async function enrol(e: SubmitEvent) {
		e.preventDefault();
		busy = 'enrol';
		problem = '';
		try {
			const start = await postJson<EnrolmentChallenge & { message?: string }>(
				resolve('/(portal)/agent/approvers')
			);
			if (!start.ok) {
				problem = start.data.message ?? 'Could not start.';
				return;
			}
			const body = await enrolApprover(start.data, approverName.trim());
			const done = await postJson<{ message?: string }>(
				resolve('/(portal)/agent/approvers/finish'),
				{ name: body.name, approval: body.approval, wrappedSeed: body.wrappedSeed }
			);
			if (!done.ok) problem = done.data.message ?? 'Could not enrol.';
			else await invalidateAll();
		} catch (err) {
			if (!isCancelled(err)) problem = err instanceof Error ? err.message : 'Could not enrol.';
		} finally {
			busy = '';
		}
	}
	async function approve(script: {
		scriptId: string;
		version: number;
		statementBytes: string;
		digest: string;
	}) {
		if (!data.approvals?.me) return;
		busy = `${script.scriptId}:${script.version}`;
		problem = '';
		try {
			const body = await approveStatement({
				statementBytes: script.statementBytes,
				digest: script.digest,
				rpId: data.approvals.rpId,
				prfSalt: data.approvals.prfSalt,
				me: data.approvals.me
			} as unknown as ApprovalTarget);
			const done = await postJson<{ message?: string }>(
				resolve('/(portal)/agent/approve/[script]/[version]', {
					script: script.scriptId,
					version: String(script.version)
				}),
				body
			);
			if (!done.ok) problem = done.data.message ?? 'Could not approve it.';
			else await invalidateAll();
		} catch (err) {
			if (!isCancelled(err)) problem = err instanceof Error ? err.message : 'Could not approve it.';
		} finally {
			busy = '';
		}
	}
	// A one-off run: approved for that run only, on the devices it names.
	async function approveAdhoc(run: { id: string; statementBytes: string; digest: string }) {
		if (!data.approvals?.me) return;
		busy = `adhoc:${run.id}`;
		problem = '';
		try {
			const body = await approveStatement({
				statementBytes: run.statementBytes,
				digest: run.digest,
				rpId: data.approvals.rpId,
				prfSalt: data.approvals.prfSalt,
				me: data.approvals.me
			} as unknown as ApprovalTarget);
			const done = await postJson<{ message?: string }>(
				resolve('/(portal)/agent/approve-adhoc/[id]', { id: run.id }),
				body
			);
			if (!done.ok) problem = done.data.message ?? 'Could not approve it.';
			else await invalidateAll();
		} catch (err) {
			if (!isCancelled(err)) problem = err instanceof Error ? err.message : 'Could not approve it.';
		} finally {
			busy = '';
		}
	}
	// Secret bindings: which of the company's vault items fills a script's
	// bound secret on its devices.
	type Binding = NonNullable<typeof data.bindings>['bindings'][number];
	const BINDING_STATUS: Record<string, { label: string; tone: 'success' | 'warning' | 'neutral' }> =
		{
			active: { label: 'Active', tone: 'success' },
			pending: { label: 'Waiting for Approvals', tone: 'warning' },
			revoked: { label: 'Revoked', tone: 'neutral' }
		};
	const liveApprovals = (b: Binding) => b.approvals.filter((a) => !a.revoked);
	let bindScript = $state('');
	let bindSlot = $state('');
	let bindItem = $state('');
	let bindingProblem = $state('');
	let chosenScript = $derived(
		data.bindings?.scripts.find((s) => s.scriptId === bindScript) ?? data.bindings?.scripts[0]
	);
	let chosenSlot = $derived(
		chosenScript?.slots.includes(bindSlot) ? bindSlot : (chosenScript?.slots[0] ?? '')
	);
	async function bind(e: SubmitEvent) {
		e.preventDefault();
		if (!chosenScript) return;
		busy = 'bind';
		bindingProblem = '';
		const done = await postJson<{ message?: string }>(resolve('/(portal)/agent/bindings'), {
			scriptId: chosenScript.scriptId,
			slot: chosenSlot,
			itemId: bindItem
		});
		busy = '';
		if (!done.ok) bindingProblem = done.data.message ?? 'Could not bind it.';
		else {
			bindItem = '';
			await invalidateAll();
		}
	}
	async function approveBinding(b: Binding) {
		if (!data.bindings?.me) return;
		busy = `binding:${b.id}`;
		bindingProblem = '';
		try {
			const body = await approveStatement({
				statementBytes: b.statementBytes,
				digest: b.digest,
				rpId: data.bindings.rpId,
				prfSalt: data.bindings.prfSalt,
				me: data.bindings.me
			} as unknown as ApprovalTarget);
			const done = await postJson<{ message?: string }>(
				resolve('/(portal)/agent/bindings/[id]/approve', { id: b.id }),
				body
			);
			if (!done.ok) bindingProblem = done.data.message ?? 'Could not approve it.';
			else await invalidateAll();
		} catch (err) {
			if (!isCancelled(err))
				bindingProblem = err instanceof Error ? err.message : 'Could not approve it.';
		} finally {
			busy = '';
		}
	}
	async function revokeBinding(b: Binding) {
		busy = `binding:${b.id}`;
		bindingProblem = '';
		const done = await postJson<{ message?: string }>(
			resolve('/(portal)/agent/bindings/[id]/revoke', { id: b.id })
		);
		busy = '';
		if (!done.ok) bindingProblem = done.data.message ?? 'Could not revoke it.';
		else await invalidateAll();
	}
	const RUN_TONE: Record<string, 'success' | 'warning' | 'danger' | 'neutral'> = {
		succeeded: 'success',
		running: 'warning',
		failed: 'danger',
		rejected: 'danger',
		timed_out: 'danger'
	};
	const when = (v: string | null | undefined) => (v ? new Date(v).toLocaleString() : 'never');
	const SCAN_TONE: Record<string, 'success' | 'warning' | 'danger' | 'neutral' | 'info'> = {
		succeeded: 'success',
		running: 'info',
		failed: 'danger',
		rejected: 'danger',
		timed_out: 'warning'
	};
	const CEILING = {
		inventory: 'Inventory only: no code can run',
		scripts: 'Approved scripts',
		'scripts+adhoc': 'Approved and one-off scripts, each approved'
	} as Record<string, string>;
	const TONE = {
		pending: 'warning',
		active: 'success',
		quarantined: 'danger',
		revoked: 'neutral'
	} as const;
</script>

<svelte:head>
	<title>Huxley Agent · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<div>
		<h1 class="text-2xl font-semibold text-fg">Huxley Agent</h1>
		<p class="mt-1 text-fg-muted">
			{data.me.orgName}’s devices with the Huxley Agent, and what it may do on each. A device’s
			ceiling is set on the device itself: your provider can lower it, but can’t raise it.
		</p>
	</div>

	<Card title="Devices">
		{#if data.agents.devices.length === 0}
			<EmptyState title="No devices have the agent" description="">
				{#snippet icon()}<MonitorSmartphone size={20} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Devices with the agent">
				{#each data.agents.devices as device (device.id)}
					<li class="flex flex-col gap-1 py-3 text-sm first:pt-0 last:pb-0">
						<p class="font-medium text-fg">
							{#if device.assetId}
								<a
									class="underline"
									href={resolve('/(portal)/assets/[id]', { id: device.assetId })}
								>
									{device.hostname}
								</a>
							{:else}
								{device.hostname}
							{/if}
							<Badge tone={TONE[device.status]}>{device.status}</Badge>
						</p>
						<p class="text-xs text-fg-muted">
							{device.os}{#if device.osVersion}&nbsp;{device.osVersion}{/if}
							· {device.ceiling
								? (CEILING[device.ceiling] ?? device.ceiling)
								: 'ceiling not reported'}
							· last check-in {when(device.lastSeenAt)}
							{#if device.agentVersion}· agent {device.agentVersion}{/if}
						</p>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>

	{#if data.agents.relays.length || data.agents.relayList.length || data.agents.siteRelayLists.length}
		<Card
			title="Relays"
			description="Your devices that pass other devices' connections on to your provider, for sites without internet access. They can't read or change what they pass on."
		>
			{#if data.agents.relays.length}
				<ul class="flex flex-col divide-y divide-border" aria-label="Relays">
					{#each data.agents.relays as relay (relay.deviceId)}
						{@const shown = relayState(relay)}
						<li class="flex flex-col gap-1 py-3 text-sm first:pt-0 last:pb-0">
							<p class="font-medium text-fg">
								{relay.hostname}
								<Badge tone={shown.tone}>{shown.label}</Badge>
							</p>
							<p class="text-xs text-fg-muted">
								Listens on <code>{relay.listen}</code> · {relay.agents}
								{relay.agents === 1 ? 'device' : 'devices'} connected through it · last seen {when(
									relay.lastSeenAt
								)}
							</p>
						</li>
					{/each}
				</ul>
			{:else}
				<p class="text-sm text-fg-muted">None of your devices is a relay.</p>
			{/if}
			{#if data.agents.relayList.length}
				<p class="mt-3 text-xs text-fg-muted">
					Your provider has your devices try these relays after the ones in their own config:
					{#each data.agents.relayList as r, i (r)}{i ? ', ' : ''}<code>{r}</code>{/each}.
				</p>
			{/if}
			{#each data.agents.siteRelayLists as list (list.siteId)}
				<p class="mt-3 text-xs text-fg-muted">
					At {list.siteName}, your devices try these instead:
					{#each list.relays as r, i (r)}{i ? ', ' : ''}<code>{r}</code>{/each}.
				</p>
			{/each}
		</Card>
	{/if}

	<Card
		title="Check the Connection Yourself"
		description="On a device, run huxley-agent status: the pinned CA it prints should be one of these."
	>
		<ul class="flex flex-col gap-1 font-mono text-xs break-all" aria-label="CA fingerprints">
			{#each data.agents.caFingerprints as fp (fp)}
				<li>{fp}</li>
			{/each}
		</ul>
	</Card>

	<Card
		title="What the Agent May Do Here"
		description="Lower what your provider can run on your devices. Huxley stops sending scripts at once; your devices enforce it themselves once your provider signs its next policy. You can't raise it past what's installed on a device."
	>
		{#if data.agents.canManage}
			<form method="POST" action="?/controls" use:enhance class="flex flex-col gap-3 text-sm">
				<fieldset class="flex flex-col gap-1.5">
					<legend class="sr-only">Ceiling</legend>
					{#each Object.entries(CEILING) as [value, label] (value)}
						<label class="flex items-center gap-2">
							<input type="radio" name="ceiling" {value} bind:group={ceiling} />
							{label}
						</label>
					{/each}
				</fieldset>
				<label class="flex items-center gap-2">
					<input type="checkbox" name="adhoc" bind:checked={adhoc} />
					Allow one-off scripts (each still needs an approval)
				</label>
				<label class="flex items-center gap-2">
					Approvals your own approvers must add
					<input
						type="number"
						name="coApprovals"
						min="0"
						max="5"
						bind:value={coApprovals}
						class="w-16 rounded border border-border-strong bg-surface px-2 py-1"
					/>
				</label>
				<div><Button type="submit" size="sm">Save</Button></div>
				{#if form?.message}<p class="text-fg-muted" role="status">{form.message}</p>{/if}
			</form>
		{:else}
			<p class="text-sm text-fg-muted">
				{CEILING[data.agents.controls.ceiling] ??
					data.agents.controls.ceiling}{#if !data.agents.controls.adhocEnabled}; no one-off scripts{/if}.
			</p>
		{/if}
	</Card>

	{#if data.discovery}
		{@const d = data.discovery}
		<Card
			title="Network Discovery"
			description="Your provider can find the printers, switches, cameras and other devices on your networks that can't run the agent: by having your agent devices scan your networks, or by importing them from your DHCP servers and network controllers (such as UniFi or Meraki). A device scans only the networks its own config allows. Switch it off and nothing is scanned or imported here, whatever your provider has set up."
		>
			<div class="flex flex-col gap-3 text-sm">
				<p class="flex flex-wrap items-center gap-2 text-fg">
					{#if !d.allowed}
						<Badge tone="neutral">Switched Off by You</Badge>
					{:else if d.providerEnabled}
						<Badge tone="success">On</Badge>
					{:else}
						<Badge tone="neutral">Not Turned On by Your Provider</Badge>
					{/if}
					{d.collectors.length}
					{d.collectors.length === 1 ? 'device can' : 'devices can'} scan here.
				</p>
				{#if d.canManage}
					<form method="POST" action="?/discovery" use:enhance class="flex flex-col gap-2">
						<label class="flex items-center gap-2">
							<input type="checkbox" name="allowed" checked={d.allowed} />
							Allow network discovery on our networks
						</label>
						<div><Button type="submit" size="sm">Save</Button></div>
						{#if form?.discovery}<p class="text-fg-muted" role="status">{form.discovery}</p>{/if}
					</form>
				{/if}
				{#if d.scans.length}
					<h3 class="mt-1 font-semibold text-fg">Latest Scans</h3>
					<ul class="flex flex-col divide-y divide-border" aria-label="Network scans">
						{#each d.scans.slice(0, 10) as scan (scan.id)}
							<li class="flex flex-col gap-0.5 py-2">
								<p class="text-fg">
									{scan.profileName ?? 'Scan'}{scan.deviceHostname
										? ` on ${scan.deviceHostname}`
										: ''}
									<Badge tone={SCAN_TONE[scan.status] ?? 'neutral'}>
										{scan.status.replace('_', ' ')}
									</Badge>
								</p>
								<p class="text-xs text-fg-muted">
									{when(scan.createdAt)} · {scan.ranges.join(', ')} · {scan.hosts}
									{scan.hosts === 1 ? 'host' : 'hosts'} found
									{#if scan.reason}· {scan.reason}{/if}
								</p>
							</li>
						{/each}
					</ul>
				{/if}
				{#if d.devices.length}
					<h3 class="mt-1 font-semibold text-fg">Devices Found ({d.devices.length})</h3>
					<ul class="flex flex-col divide-y divide-border" aria-label="Devices found">
						{#each d.devices as device (device.id)}
							<li class="flex flex-wrap items-baseline justify-between gap-2 py-1.5">
								<span class="text-fg">
									{device.displayName}
									<span class="text-xs text-fg-muted">
										{[device.typeName, device.vendor].filter(Boolean).join(' · ')}
									</span>
								</span>
								<span class="font-mono text-xs text-fg-muted">{device.ips.join(', ')}</span>
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		</Card>
	{/if}

	<Card
		title="Runs on Your Devices"
		description="Every script your provider ran here, who approved it, and how it went."
	>
		{#if data.runs.length === 0}
			<p class="text-sm text-fg-muted">No scripts have run on your devices.</p>
		{:else}
			<p class="mb-2 text-sm">
				<a class="underline" href={resolve('/(portal)/agent/runs.csv')} download>
					Export for Audits (CSV)
				</a>
			</p>
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Runs">
				{#each data.runs as run (run.id)}
					<li class="flex flex-col gap-1 py-2.5">
						<p class="text-fg">
							<span class="font-medium">{run.scriptName}</span>
							{run.adhoc ? 'ad-hoc' : `v${run.version}`} on {run.hostname}
							<Badge tone={RUN_TONE[run.status] ?? 'neutral'}>{run.status.replace('_', ' ')}</Badge>
						</p>
						<p class="text-xs text-fg-muted">
							{when(run.createdAt)} · approved by {run.approvers.join(', ') || 'nobody yet'}
							{#if run.exitCode !== null && run.exitCode !== undefined}· exit code {run.exitCode}{/if}
							{#if run.reason}· {run.reason}{/if}
						</p>
						{#if run.outputSummary}
							<pre
								class="overflow-x-auto font-mono text-xs whitespace-pre-wrap text-fg-muted">{run.outputSummary}</pre>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</Card>

	{#if data.approvals}
		<Card
			title="Approve Scripts for Your Devices"
			description={data.approvals.required > 0
				? `Scripts run on your devices only once ${data.approvals.required} of your approvers have approved them, as well as your provider's.`
				: 'Your approvals are optional now; require them above to make them count.'}
		>
			{#if !data.approvals.me}
				<form class="flex flex-wrap items-end gap-2 text-sm" onsubmit={enrol}>
					<label class="flex flex-col gap-1">
						Enrol yourself as an approver
						<input
							bind:value={approverName}
							required
							maxlength="200"
							placeholder="e.g. your laptop"
							class="rounded border border-border-strong bg-surface px-2 py-1"
						/>
					</label>
					<Button type="submit" size="sm" disabled={busy !== ''}>
						{busy === 'enrol' ? 'Waiting for Your Passkey…' : 'Enrol with My Passkey'}
					</Button>
				</form>
			{:else if data.approvals.scripts.length === 0}
				<p class="text-sm text-fg-muted">Your provider hasn’t approved any scripts yet.</p>
			{:else}
				<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Scripts to approve">
					{#each data.approvals.scripts as script (`${script.scriptId}:${script.version}`)}
						<li class="flex flex-wrap items-center gap-2 py-2.5">
							<span class="font-medium text-fg">{script.name}</span>
							<span class="text-fg-muted">v{script.version} · {script.language}</span>
							<span class="text-xs text-fg-subtle">
								{script.clientApprovals} of yours, {script.mspApprovals} of your provider’s
							</span>
							{#if script.approvedByMe}
								<Badge tone="success">Approved by you</Badge>
							{:else}
								<Button size="sm" disabled={busy !== ''} onclick={() => approve(script)}>
									{busy === `${script.scriptId}:${script.version}`
										? 'Waiting for Your Passkey…'
										: 'Approve'}
								</Button>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
			{#if data.approvals.me && data.approvals.adhoc.length}
				<h3 class="mt-4 text-sm font-semibold text-fg">One-Off Scripts Waiting for Approval</h3>
				<p class="text-xs text-fg-muted">
					Each is approved for one run, on the devices listed, before it expires. Read the script
					before you approve it.
				</p>
				<ul class="mt-2 flex flex-col divide-y divide-border text-sm" aria-label="One-off scripts">
					{#each data.approvals.adhoc as run (run.id)}
						<li class="flex flex-col gap-2 py-3">
							<div class="flex flex-wrap items-center gap-2">
								<span class="font-medium text-fg">{run.title}</span>
								<span class="text-fg-muted">
									{run.language === 'python' ? 'Python' : 'PowerShell'}
								</span>
								<span class="text-xs text-fg-subtle">
									{run.clientApprovals} of yours, {run.mspApprovals} of your provider’s · until
									{when(run.expiresAt)}
								</span>
							</div>
							<p class="text-xs text-fg-muted">On {run.hostnames.join(', ')}</p>
							<pre
								class="max-h-64 overflow-auto rounded bg-surface-sunken p-2 font-mono text-xs"
								aria-label="Script">{run.source}</pre>
							{#if Object.keys(run.parameters ?? {}).length}
								<pre
									class="overflow-x-auto rounded bg-surface-sunken p-2 font-mono text-xs"
									aria-label="Parameters">{JSON.stringify(run.parameters, null, 2)}</pre>
							{/if}
							<div>
								{#if run.approvedByMe}
									<Badge tone="success">Approved by you</Badge>
								{:else}
									<Button size="sm" disabled={busy !== ''} onclick={() => approveAdhoc(run)}>
										{busy === `adhoc:${run.id}` ? 'Waiting for Your Passkey…' : 'Approve This Run'}
									</Button>
								{/if}
							</div>
						</li>
					{/each}
				</ul>
			{/if}
			{#if problem}<p class="mt-2 text-sm text-danger" role="alert">{problem}</p>{/if}
		</Card>
	{/if}

	{#if data.bindings && (data.bindings.scripts.length || data.bindings.bindings.length)}
		<Card
			title="Secret Bindings"
			description="Some of your provider’s scripts fill a secret on each client’s devices from that client’s own vault item. A binding names yours; your approvers or your provider’s sign it, and your devices check it."
		>
			{#if data.bindings.bindings.length === 0}
				<p class="text-sm text-fg-muted">No bindings for your devices yet.</p>
			{:else}
				<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Secret bindings">
					{#each data.bindings.bindings as b (b.id)}
						{@const status = BINDING_STATUS[b.status] ?? BINDING_STATUS.pending}
						{@const mine = liveApprovals(b).some((a) => a.approverId === data.bindings?.me?.id)}
						<li class="flex flex-wrap items-center gap-2 py-2.5">
							<span class="font-medium text-fg">{b.scriptName}</span>
							<span class="font-mono text-fg-muted">{b.slot}</span>
							<span class="text-fg-muted">from {b.itemName}</span>
							<Badge tone={status.tone}>{status.label}</Badge>
							{#if b.status === 'pending'}
								<span class="text-xs text-fg-subtle">
									{liveApprovals(b).length} of {b.required} approvals
								</span>
							{/if}
							{#if data.bindings.canApprove && b.status !== 'revoked'}
								{#if b.status === 'pending' && data.bindings.me && !mine}
									<Button size="sm" disabled={busy !== ''} onclick={() => approveBinding(b)}>
										{busy === `binding:${b.id}` ? 'Waiting for Your Passkey…' : 'Approve'}
									</Button>
								{/if}
								<Button
									size="sm"
									variant="secondary"
									disabled={busy !== ''}
									onclick={() => revokeBinding(b)}
									aria-label="Revoke the binding of {b.slot} for {b.scriptName}"
								>
									Revoke
								</Button>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
			{#if data.bindings.canApprove && data.bindings.scripts.length}
				{#if !data.bindings.me}
					<p class="mt-3 text-sm text-fg-muted">
						Enrol as an approver above to approve bindings. You can still bind an item now.
					</p>
				{/if}
				<form class="mt-3 flex flex-wrap items-end gap-2 text-sm" onsubmit={bind}>
					<label class="flex flex-col gap-1">
						Script
						<select
							bind:value={bindScript}
							aria-label="Script"
							class="rounded border border-border-strong bg-surface px-2 py-1"
						>
							{#each data.bindings.scripts as s (s.scriptId)}
								<option value={s.scriptId}>{s.name}</option>
							{/each}
						</select>
					</label>
					<label class="flex flex-col gap-1">
						Secret
						<select
							bind:value={bindSlot}
							aria-label="Secret"
							class="rounded border border-border-strong bg-surface px-2 py-1 font-mono"
						>
							{#each chosenScript?.slots ?? [] as name (name)}
								<option value={name}>{name}</option>
							{/each}
						</select>
					</label>
					<label class="flex flex-col gap-1">
						Your vault item
						<select
							bind:value={bindItem}
							aria-label="Your vault item"
							required
							class="rounded border border-border-strong bg-surface px-2 py-1"
						>
							<option value="">Choose one…</option>
							{#each data.bindings.items as item (item.id)}
								<option value={item.id}>{item.name}</option>
							{/each}
						</select>
					</label>
					<Button type="submit" size="sm" disabled={busy !== '' || !bindItem}>Bind Item</Button>
				</form>
				{#if data.bindings.items.length === 0}
					<p class="mt-2 text-xs text-fg-subtle">
						Your company has no vault items with a secret yet; ask your provider to add one.
					</p>
				{/if}
			{/if}
			{#if bindingProblem}
				<p class="mt-2 text-sm text-danger" role="alert">{bindingProblem}</p>
			{/if}
		</Card>
	{/if}

	{#if data.agents.root}
		<Card
			title="Your Provider’s Signing Root"
			description="Your devices accept policies only from this key. Compare the fingerprint with what your provider tells you."
		>
			<p class="text-sm text-fg">
				Kept {data.agents.root.custody === 'kms'
					? 'in a cloud key management service'
					: 'offline, under hardware security keys'}
			</p>
			<p class="mt-1 font-mono text-xs break-all text-fg-muted">{data.agents.root.fingerprint}</p>
		</Card>
	{/if}
</div>

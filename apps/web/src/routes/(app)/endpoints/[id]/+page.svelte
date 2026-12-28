<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Dialog, Field, Input } from '@usehuxley/ui';
	import { scanStatus } from '#lib/discovery/scans.ts';
	import { ChevronRight, Lock, LockOpen, Search } from '@lucide/svelte';
	import Chip from '#lib/lists/Chip.svelte';
	import {
		bytes,
		ceilingLabel,
		deviceStatus,
		duration,
		osLabel,
		TASK_TONE
	} from '#lib/agents/labels.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let device = $derived(data.device);
	let status = $derived(deviceStatus(device.status));
	let canManage = $derived(data.user.grantedPermissions.includes('agent:manage'));

	// What the agent reports (crates/huxley-agent-proto/src/inventory.rs).
	type Inventory = {
		role?: string;
		os?: { family: string; name: string; version?: string; kernel?: string; arch: string };
		hardware?: {
			manufacturer?: string;
			model?: string;
			serial?: string;
			cpu?: string;
			cpu_cores?: number;
			memory_bytes?: number;
			virtual_machine?: boolean;
		};
		disks?: {
			mount: string;
			filesystem?: string;
			size_bytes: number;
			free_bytes: number;
			encrypted?: boolean;
		}[];
		network?: { name: string; mac?: string; addresses?: string[] }[];
		software?: { name: string; version?: string; publisher?: string }[];
		local_admins?: string[];
		uptime_seconds?: number;
		pending_reboot?: boolean;
		last_user?: string;
	};
	let inv: Inventory | null = $derived(data.inventory?.data ?? null);

	const when = (v: string | null | undefined) => (v ? new Date(v).toLocaleString() : '');

	let softwareQuery = $state('');
	const SOFTWARE_SHOWN = 200;
	let software = $derived.by(() => {
		const q = softwareQuery.trim().toLowerCase();
		return (inv?.software ?? []).filter(
			(s) => !q || `${s.name} ${s.version ?? ''} ${s.publisher ?? ''}`.toLowerCase().includes(q)
		);
	});

	let openTask: string | null = $state(null);
	let revoking = $state(false);
	$effect(() => {
		if (form?.message) revoking = false;
	});

	let facts = $derived(
		[
			['Organization', data.orgName ?? 'Another organization'],
			[
				'Operating system',
				`${osLabel(device.os)}${device.osVersion ? ` ${device.osVersion}` : ''}`
			],
			['Architecture', device.arch],
			['Serial number', device.serial],
			['Agent version', device.agentVersion],
			['Can run', ceilingLabel(device.ceiling)],
			[
				'Last seen',
				device.lastSeenAt ? `${ago(device.lastSeenAt)} (${when(device.lastSeenAt)})` : 'Never'
			],
			[
				'Connected via',
				device.viaRelayId
					? `The relay ${device.viaRelayHostname ?? 'in another organization'}`
					: null
			],
			['Enrolled', when(device.createdAt)],
			['Approved', when(device.approvedAt)],
			['Certificate expires', when(device.certExpiresAt)]
		].filter((f): f is [string, string] => !!f[1])
	);
</script>

<PageTitle title={`${device.hostname} · Endpoints`} />

{#snippet heading(text: string)}
	<h2 class="mb-2 text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">{text}</h2>
{/snippet}

<div class="flex flex-col gap-5">
	<nav class="flex items-center gap-1 text-[13px] text-fg-subtle" aria-label="Breadcrumb">
		<a href={resolve('/(app)/endpoints')} class="hover:text-fg hover:underline">Endpoints</a>
		<ChevronRight size={14} aria-hidden="true" />
		<span class="text-fg">{device.hostname}</span>
	</nav>

	<div class="flex flex-wrap items-end gap-4">
		<div class="min-w-0">
			<h1
				class="flex flex-wrap items-center gap-3 text-[26px] leading-tight font-extrabold tracking-tight text-fg"
			>
				{device.hostname}
				<Chip tone={status.tone}>
					<span class="mr-1 size-[7px] rounded-full bg-current"></span>{status.label}
				</Chip>
			</h1>
			<p class="mt-1 text-[13.5px] text-fg-subtle">
				{data.orgName ?? 'Another organization'} · {osLabel(device.os)}{device.osVersion
					? ` ${device.osVersion}`
					: ''}
				{#if device.assetId}
					·
					<a
						class="text-accent hover:underline"
						href={resolve('/(app)/assets/[id]', { id: device.assetId })}
					>
						Asset
					</a>
				{/if}
			</p>
		</div>
		{#if canManage && device.status !== 'revoked'}
			<div class="ml-auto flex items-center gap-2">
				{#if device.status !== 'active'}
					<form method="POST" action="?/approve" use:enhance>
						<Button type="submit" variant="primary">Approve</Button>
					</form>
				{/if}
				<Button variant="danger" onclick={() => (revoking = true)}>Revoke</Button>
			</div>
		{/if}
	</div>

	{#if form?.message}
		<p class="text-sm text-fg" role="status">{form.message}</p>
	{/if}
	{#if device.statusReason}
		<p
			class="rounded-card px-3.5 py-2.5 text-[13.5px] {device.status === 'quarantined'
				? 'bg-danger-soft text-danger'
				: 'bg-surface-sunken text-fg-muted'}"
		>
			{device.statusReason}
		</p>
	{/if}

	<div class="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_340px]">
		<div class="flex min-w-0 flex-col gap-5">
			<section class="rounded-card border border-border bg-surface p-4" aria-label="Inventory">
				<div class="mb-3 flex flex-wrap items-baseline gap-2">
					<h2 class="font-bold text-fg">Inventory</h2>
					{#if data.inventory}
						<span class="text-[12.5px] text-fg-subtle">
							collected {ago(data.inventory.collectedAt)}
							{#if data.inventory.syncedAt}· in the CMDB {ago(data.inventory.syncedAt)}{/if}
						</span>
					{/if}
				</div>
				{#if data.inventory?.syncProblem}
					<p class="mb-3 rounded-card bg-warning-soft px-3 py-2 text-[13px] text-warning">
						It couldn't reach the CMDB: {data.inventory.syncProblem}
					</p>
				{/if}
				{#if !inv}
					<p class="text-[13.5px] text-fg-subtle">
						No inventory yet. The device sends one once it's approved and connected.
					</p>
				{:else}
					<div class="flex flex-col gap-5">
						<dl class="grid gap-x-6 gap-y-2 text-[13.5px] sm:grid-cols-2">
							{#each [['System', [inv.hardware?.manufacturer, inv.hardware?.model]
										.filter(Boolean)
										.join(' ')], ['Role', inv.role === 'server' ? 'Server' : inv.role === 'workstation' ? 'Workstation' : inv.role], ['OS', [inv.os?.name, inv.os?.version]
										.filter(Boolean)
										.join(' ')], ['Kernel', inv.os?.kernel], ['Processor', [inv.hardware?.cpu, inv.hardware?.cpu_cores ? `${inv.hardware.cpu_cores} cores` : '']
										.filter(Boolean)
										.join(', ')], ['Memory', bytes(inv.hardware?.memory_bytes)], ['Virtual machine', inv.hardware?.virtual_machine === undefined ? '' : inv.hardware.virtual_machine ? 'Yes' : 'No'], ['Up for', duration(inv.uptime_seconds)], ['Restart pending', inv.pending_reboot === undefined || inv.pending_reboot === null ? '' : inv.pending_reboot ? 'Yes' : 'No'], ['Last signed in', inv.last_user]].filter((f) => !!f[1]) as [label, value] (label)}
								<div class="flex min-w-0 gap-2">
									<dt class="w-32 flex-none text-fg-subtle">{label}</dt>
									<dd class="min-w-0 break-words text-fg">{value}</dd>
								</div>
							{/each}
						</dl>

						{#if inv.disks?.length}
							<div>
								{@render heading('Disks')}
								<ul class="flex flex-col divide-y divide-border text-[13px]" aria-label="Disks">
									{#each inv.disks as disk (disk.mount)}
										{@const used = disk.size_bytes ? 1 - disk.free_bytes / disk.size_bytes : 0}
										<li class="flex flex-wrap items-center gap-3 py-2">
											<span class="w-28 flex-none truncate font-mono text-fg" title={disk.mount}>
												{disk.mount}
											</span>
											<span
												class="h-1.5 w-32 flex-none overflow-hidden rounded-full bg-surface-sunken"
												aria-hidden="true"
											>
												<span
													class="block h-full rounded-full {used > 0.9 ? 'bg-danger' : 'bg-accent'}"
													style="width:{Math.round(used * 100)}%"
												></span>
											</span>
											<span class="text-fg-muted">
												{bytes(disk.free_bytes)} free of {bytes(disk.size_bytes)}
												{#if disk.filesystem}· {disk.filesystem}{/if}
											</span>
											{#if disk.encrypted === true}
												<Chip tone="success"><Lock size={12} class="mr-1" />Encrypted</Chip>
											{:else if disk.encrypted === false}
												<Chip tone="warning"><LockOpen size={12} class="mr-1" />Not encrypted</Chip>
											{/if}
										</li>
									{/each}
								</ul>
							</div>
						{/if}

						{#if inv.network?.length}
							<div>
								{@render heading('Network')}
								<ul class="flex flex-col divide-y divide-border text-[13px]" aria-label="Network">
									{#each inv.network as nic (nic.name)}
										<li class="flex flex-wrap gap-x-3 gap-y-1 py-2">
											<span class="w-28 flex-none truncate font-medium text-fg">{nic.name}</span>
											{#if nic.mac}<span class="font-mono text-fg-subtle">{nic.mac}</span>{/if}
											<span class="font-mono break-all text-fg-muted">
												{(nic.addresses ?? []).join(', ')}
											</span>
										</li>
									{/each}
								</ul>
							</div>
						{/if}

						{#if inv.local_admins?.length}
							<div>
								{@render heading('Local administrators')}
								<div class="flex flex-wrap gap-1.5">
									{#each inv.local_admins as admin (admin)}<Chip>{admin}</Chip>{/each}
								</div>
							</div>
						{/if}

						{#if inv.software?.length}
							<div>
								<div class="mb-2 flex flex-wrap items-center gap-2">
									<h2 class="text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">
										Software · {inv.software.length}
									</h2>
									<label
										class="ml-auto inline-flex h-[28px] w-56 items-center gap-1.5 rounded-full border border-border-strong bg-surface px-3 text-fg-subtle focus-within:border-accent"
									>
										<Search size={14} aria-hidden="true" />
										<input
											class="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none"
											placeholder="Search software"
											aria-label="Search software"
											autocomplete="off"
											bind:value={softwareQuery}
										/>
									</label>
								</div>
								<div class="max-h-96 overflow-y-auto rounded-card border border-border">
									<table class="w-full border-collapse text-[13px]" aria-label="Software">
										<tbody>
											{#each software.slice(0, SOFTWARE_SHOWN) as app, i (i)}
												<tr class="border-b border-border last:border-b-0">
													<td class="px-2.5 py-1.5 text-fg">{app.name}</td>
													<td class="px-2.5 py-1.5 font-mono text-[12px] text-fg-muted">
														{app.version ?? ''}
													</td>
													<td class="px-2.5 py-1.5 text-fg-subtle">{app.publisher ?? ''}</td>
												</tr>
											{:else}
												<tr><td class="px-2.5 py-3 text-fg-subtle">Nothing matches.</td></tr>
											{/each}
										</tbody>
									</table>
								</div>
								{#if software.length > SOFTWARE_SHOWN}
									<p class="mt-1 text-xs text-fg-subtle">
										Showing {SOFTWARE_SHOWN} of {software.length}. Search to narrow it down.
									</p>
								{/if}
							</div>
						{/if}
					</div>
				{/if}
			</section>

			<section class="rounded-card border border-border bg-surface p-4" aria-label="Recent tasks">
				<h2 class="mb-3 font-bold text-fg">Recent Tasks</h2>
				{#if !data.tasks.length}
					<p class="text-[13.5px] text-fg-subtle">
						Nothing has run here yet. Run a published script on devices from its page under
						<a class="text-accent hover:underline" href={resolve('/(app)/scripts')}>Scripts</a>.
					</p>
				{:else}
					<ul class="flex flex-col divide-y divide-border text-[13px]" aria-label="Tasks">
						{#each data.tasks as task (task.id)}
							<li class="py-2">
								<button
									type="button"
									class="flex w-full flex-wrap items-center gap-2 text-left"
									aria-expanded={openTask === task.id}
									onclick={() => (openTask = openTask === task.id ? null : task.id)}
								>
									<Chip tone={TASK_TONE[task.status] ?? 'neutral'}>
										{task.status.replace('_', ' ')}
									</Chip>
									<span class="font-medium text-fg">{task.scriptName}</span>
									<span class="text-fg-subtle">
										{task.adhocRunId ? 'ad-hoc' : task.version ? `v${task.version}` : ''} · {ago(
											task.createdAt
										)}
									</span>
								</button>
								{#if openTask === task.id}
									<div class="mt-2 flex flex-col gap-1 rounded-card bg-surface-sunken p-2.5">
										{#if task.scriptId}
											<a
												class="text-accent hover:underline"
												href={resolve('/(app)/scripts/[id]', { id: task.scriptId })}
											>
												Open the Script
											</a>
										{:else if task.adhocRunId}
											<a
												class="text-accent hover:underline"
												href={resolve('/(app)/settings/agents/adhoc/[id]', { id: task.adhocRunId })}
											>
												Open the Ad-Hoc Run
											</a>
										{/if}
										<p class="text-fg-subtle">Queued {when(task.createdAt)}</p>
										{#if task.reason}<p class="text-fg-muted">{task.reason}</p>{/if}
										{#if task.exitCode !== null && task.exitCode !== undefined}
											<p class="text-fg-muted">Exit code {task.exitCode}</p>
										{/if}
										{#if task.stdout}
											<pre
												class="max-h-60 overflow-auto font-mono text-[11.5px] whitespace-pre-wrap text-fg">{task.stdout}</pre>
										{/if}
										{#if task.stderr}
											<pre
												class="max-h-40 overflow-auto font-mono text-[11.5px] whitespace-pre-wrap text-danger">{task.stderr}</pre>
										{/if}
										{#if task.outputTruncated}
											<p class="text-fg-subtle">Output was cut short.</p>
										{/if}
									</div>
								{/if}
							</li>
						{/each}
					</ul>
				{/if}
			</section>
		</div>

		<aside class="flex flex-col gap-5">
			<section class="rounded-card border border-border bg-surface p-4" aria-label="Device">
				<h2 class="mb-3 font-bold text-fg">Device</h2>
				<dl class="flex flex-col gap-2 text-[13px]">
					{#each facts as [label, value] (label)}
						<div class="flex flex-col">
							<dt class="text-xs text-fg-subtle">{label}</dt>
							<dd class="break-words text-fg">{value}</dd>
						</div>
					{/each}
				</dl>
			</section>
			{#if data.discovery}
				{@const c = data.discovery.collector}
				<section class="rounded-card border border-border bg-surface p-4" aria-label="Discovery">
					<h2 class="mb-3 font-bold text-fg">Discovery</h2>
					{#if !c.discovery}
						<p class="text-[13px] text-fg-muted">
							Off. Add a <code>[discovery]</code> section with an <code>allow</code> list to its agent
							config to let it scan its networks.
						</p>
					{:else}
						<dl class="flex flex-col gap-2 text-[13px]">
							<div class="flex flex-col">
								<dt class="text-xs text-fg-subtle">Its config allows</dt>
								<dd class="text-fg">
									{c.allowCount}
									{c.allowCount === 1 ? 'network' : 'networks'}, at most {c.maxRatePps} probes a second
								</dd>
							</div>
							<div class="flex flex-col">
								<dt class="text-xs text-fg-subtle">Ping</dt>
								<dd class="text-fg">
									{c.icmp ? 'Available' : 'Not available (the system doesn’t let it ping)'}
								</dd>
							</div>
							<div class="flex flex-col">
								<dt class="text-xs text-fg-subtle">Now</dt>
								<dd class="text-fg">
									{c.runningScanId ? 'Scanning' : c.online ? 'Ready' : 'Offline'}
								</dd>
							</div>
						</dl>
					{/if}
					{#if data.discovery.scans.length}
						<h3 class="mt-3 mb-1 text-xs font-bold text-fg-subtle">Latest Scans</h3>
						<ul class="flex flex-col gap-1 text-[13px]" aria-label="Latest scans">
							{#each data.discovery.scans as s (s.id)}
								{@const st = scanStatus(s)}
								<li class="flex items-center justify-between gap-2">
									<span class="text-fg-muted">{when(s.createdAt)}</span>
									<span class="flex items-center gap-1.5">
										<Badge tone={st.tone}>{st.label}</Badge>
										<span class="text-fg tabular-nums">{s.hosts}</span>
									</span>
								</li>
							{/each}
						</ul>
					{/if}
				</section>
			{/if}
			<section class="rounded-card border border-border bg-surface p-4" aria-label="Connection">
				<h2 class="mb-3 font-bold text-fg">Connection</h2>
				<dl class="flex flex-col gap-2 text-[13px]">
					{#if device.suites.length}
						<div class="flex flex-col">
							<dt class="text-xs text-fg-subtle">Signature suites it supports</dt>
							<dd class="flex flex-wrap gap-1.5 pt-0.5">
								{#each device.suites as suite (suite)}<Chip>{suite}</Chip>{/each}
							</dd>
						</div>
					{/if}
					<div class="flex flex-col">
						<dt class="text-xs text-fg-subtle">Sealed-secrets key (x25519 + ML-KEM-1024)</dt>
						<dd class="font-mono text-[11.5px] break-all text-fg-muted">
							{device.kemFingerprint}
						</dd>
					</div>
				</dl>
			</section>
		</aside>
	</div>
</div>

<Dialog
	bind:open={revoking}
	title="Revoke {device.hostname}?"
	description="It's cut off on its next call and can't connect again. To bring it back, enrol it again with a new token."
>
	<form method="POST" action="?/revoke" use:enhance class="flex flex-col gap-4">
		<Field
			label="Why (optional)"
			for="revoke-reason"
			hint="Kept with the device and in the audit log."
		>
			<Input id="revoke-reason" name="reason" maxlength={500} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button variant="ghost" onclick={() => (revoking = false)}>Cancel</Button>
			<Button type="submit" variant="danger">Revoke</Button>
		</div>
	</form>
</Dialog>

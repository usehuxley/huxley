<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { MonitorSmartphone } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let ceiling = $state('');
	let adhoc = $state(true);
	$effect(() => {
		ceiling = data.agents.controls.ceiling;
		adhoc = data.agents.controls.adhocEnabled;
	});
	const RUN_TONE: Record<string, 'success' | 'warning' | 'danger' | 'neutral'> = {
		succeeded: 'success',
		running: 'warning',
		failed: 'danger',
		rejected: 'danger',
		timed_out: 'danger'
	};
	const when = (v: string | null | undefined) => (v ? new Date(v).toLocaleString() : 'never');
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
	<title>Huxley agent · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<div>
		<h1 class="text-2xl font-semibold text-fg">Huxley agent</h1>
		<p class="mt-1 text-fg-muted">
			{data.me.orgName}’s devices with the Huxley agent, and what it may do on each. A device’s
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

	<Card
		title="Check the connection yourself"
		description="On a device, run huxley-agent status: the pinned CA it prints should be one of these."
	>
		<ul class="flex flex-col gap-1 font-mono text-xs break-all" aria-label="CA fingerprints">
			{#each data.agents.caFingerprints as fp (fp)}
				<li>{fp}</li>
			{/each}
		</ul>
	</Card>

	<Card
		title="What the agent may do here"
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

	<Card
		title="Runs on your devices"
		description="Every script your provider ran here, who approved it, and how it went."
	>
		{#if data.runs.length === 0}
			<p class="text-sm text-fg-muted">No scripts have run on your devices.</p>
		{:else}
			<p class="mb-2 text-sm">
				<a class="underline" href={resolve('/(portal)/agent/runs.csv')} download>
					Export for audits (CSV)
				</a>
			</p>
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Runs">
				{#each data.runs as run (run.id)}
					<li class="flex flex-col gap-1 py-2.5">
						<p class="text-fg">
							<span class="font-medium">{run.scriptName}</span>
							v{run.version} on {run.hostname}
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

	{#if data.agents.root}
		<Card
			title="Your provider’s signing root"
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

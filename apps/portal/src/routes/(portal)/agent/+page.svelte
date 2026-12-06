<script lang="ts">
	import { resolve } from '$app/paths';
	import { MonitorSmartphone } from '@lucide/svelte';
	import { Badge, Card, EmptyState } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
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
</div>

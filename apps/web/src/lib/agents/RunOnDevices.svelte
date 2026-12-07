<script lang="ts">
	/**
	 * Runs the approved script version on devices (agent:run): pick devices,
	 * fill in the parameters (checked against the approved schema, on the
	 * server and again on each device), and see the recent runs.
	 */
	import { enhance } from '$app/forms';
	import { Badge, Button, FormRenderer } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	type Task = components['schemas']['AgentTask'];
	let {
		version,
		parameters,
		devices,
		runs,
		approved
	}: {
		version: number;
		parameters: unknown;
		devices: { id: string; hostname: string; os: string; orgId: string }[];
		runs: Task[];
		approved: boolean;
	} = $props();

	let values = $state<Record<string, unknown>>({});
	let chosen = $state<string[]>([]);
	let open = $state<string | null>(null);
	const TONE: Record<string, 'success' | 'warning' | 'danger' | 'neutral'> = {
		succeeded: 'success',
		queued: 'neutral',
		delivered: 'neutral',
		accepted: 'neutral',
		running: 'warning',
		failed: 'danger',
		rejected: 'danger',
		timed_out: 'danger',
		expired: 'neutral'
	};
</script>

<section class="flex flex-col gap-2" aria-label="Run on devices">
	<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">
		Run on devices · version {version}
	</h3>
	{#if !approved}
		<p class="text-[13px] text-fg-muted">It runs once it has enough approvals.</p>
	{:else if devices.length === 0}
		<p class="text-[13px] text-fg-muted">
			No active devices whose installed ceiling allows scripts.
		</p>
	{:else}
		<form method="POST" action="?/runOnDevices" use:enhance class="flex flex-col gap-2">
			<input type="hidden" name="version" value={version} />
			<input type="hidden" name="parameters" value={JSON.stringify(values)} />
			<fieldset class="flex max-h-40 flex-col gap-1 overflow-y-auto text-[13px]">
				<legend class="sr-only">Devices</legend>
				{#each devices as d (d.id)}
					<label class="flex items-center gap-2">
						<input type="checkbox" name="deviceId" value={d.id} bind:group={chosen} />
						<span class="text-fg">{d.hostname}</span>
						<span class="text-fg-subtle">{d.os}</span>
					</label>
				{/each}
			</fieldset>
			<FormRenderer schema={parameters} bind:values idPrefix="run-param" />
			<label class="flex items-center gap-2 text-[13px] text-fg-muted">
				Timeout (seconds)
				<input
					name="timeoutSecs"
					type="number"
					min="1"
					max="3600"
					value="300"
					class="w-24 rounded-control border border-border-strong bg-surface px-2 py-1 text-fg"
				/>
			</label>
			<div>
				<Button size="sm" type="submit" disabled={chosen.length === 0}>
					Run on {chosen.length || ''}
					{chosen.length === 1 ? 'device' : 'devices'}
				</Button>
			</div>
			<p class="text-[12px] text-fg-subtle">
				Each device checks the approvals, the policy and the parameters itself before it runs
				anything. Up to 25 devices of one client per run.
			</p>
		</form>
	{/if}
	{#if runs.length}
		<ul class="flex flex-col gap-1 text-[13px]" aria-label="Recent runs">
			{#each runs as run (run.id)}
				<li>
					<button
						type="button"
						class="flex w-full items-center gap-2 text-left"
						onclick={() => (open = open === run.id ? null : run.id)}
					>
						<Badge tone={TONE[run.status] ?? 'neutral'}>{run.status.replace('_', ' ')}</Badge>
						<span class="text-fg">{run.hostname}</span>
						<span class="text-fg-subtle">
							v{run.version} · {new Date(run.createdAt).toLocaleString()}
						</span>
					</button>
					{#if open === run.id}
						<div class="mt-1 flex flex-col gap-1 rounded-card bg-surface-sunken p-2">
							{#if run.reason}<p class="text-fg-muted">{run.reason}</p>{/if}
							{#if run.exitCode !== null && run.exitCode !== undefined}
								<p class="text-fg-muted">Exit code {run.exitCode}</p>
							{/if}
							{#if run.stdout}
								<pre
									class="max-h-60 overflow-auto font-mono text-[11.5px] whitespace-pre-wrap text-fg">{run.stdout}</pre>
							{/if}
							{#if run.stderr}
								<pre
									class="max-h-40 overflow-auto font-mono text-[11.5px] whitespace-pre-wrap text-danger">{run.stderr}</pre>
							{/if}
							{#if run.outputTruncated}<p class="text-fg-subtle">Output was cut short.</p>{/if}
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
</section>

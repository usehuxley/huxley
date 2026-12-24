<script lang="ts">
	/**
	 * Runs the approved script version on devices (agent:run): pick devices,
	 * fill in the parameters (checked against the approved schema, on the
	 * server and again on each device), choose the vault item for each of
	 * the version's secrets (sealed to each device by the server), and see
	 * the recent runs.
	 */
	import { invalidateAll } from '$app/navigation';
	import { Badge, Button, FormRenderer, toast } from '@usehuxley/ui';
	import { fromB64url, passkeyAssert } from '#lib/agent-crypto.ts';
	import { isCancelled, postJson } from '#lib/passkey.ts';
	import type { components } from '@usehuxley/api-client';

	type Task = components['schemas']['AgentTask'];
	let {
		version,
		parameters,
		secrets = [],
		vaultItems = [],
		providerOrgId = null,
		devices,
		runs,
		approved
	}: {
		version: number;
		parameters: unknown;
		/** The version's secret slots. */
		secrets?: {
			name: string;
			description?: string | null;
			allowedItems?: string[];
			/** Filled on each client's devices from that client's binding. */
			bound?: boolean;
		}[];
		/** Vault items with a secret that the person can see. */
		vaultItems?: { id: string; name: string; orgId: string; orgName: string }[];
		providerOrgId?: string | null;
		devices: { id: string; hostname: string; os: string; orgId: string }[];
		runs: Task[];
		approved: boolean;
	} = $props();
	// The vault item filling each secret, by slot name.
	let filled = $state<Record<string, string>>({});
	// Items each chosen device may receive: its own client's, or the
	// provider's (the server checks this per device too).
	let usable = $derived.by(() => {
		const orgs = new Set(devices.filter((d) => chosen.includes(d.id)).map((d) => d.orgId));
		return vaultItems.filter(
			(i) => i.orgId === providerOrgId || orgs.size === 0 || (orgs.size === 1 && orgs.has(i.orgId))
		);
	});
	// Of those, the ones a slot may be filled from (the version may limit
	// it to some vault items; the server and each device check this too).
	const choicesFor = (slot: { allowedItems?: string[] }) =>
		slot.allowedItems?.length ? usable.filter((i) => slot.allowedItems?.includes(i.id)) : usable;
	// A pick counts only while it suits the chosen devices: choosing a
	// device of another client drops a client item picked before.
	let picked = $derived(
		Object.fromEntries(
			secrets
				.map((s) => [s.name, filled[s.name], s] as const)
				.filter(([, id, s]) => id && choicesFor(s).some((i) => i.id === id))
				.map(([name, id]) => [name, id])
		) as Record<string, string>
	);
	// A bound secret needs no pick: each device's client's binding fills
	// it (a pick, where the version also allows some items, is for clients
	// without one).
	let missing = $derived(secrets.filter((s) => !s.bound && !picked[s.name]).map((s) => s.name));

	let values = $state<Record<string, unknown>>({});
	let chosen = $state<string[]>([]);
	let open = $state<string | null>(null);
	let timeout = $state(300);
	let busy = $state(false);
	let message = $state('');

	// Large runs (more than 25 devices, several clients, or past the
	// person's sliding window) need their passkey over exactly this run.
	async function run(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		message = '';
		const base = window.location.pathname;
		const request = {
			version,
			deviceIds: chosen,
			parameters: values,
			timeoutSecs: timeout,
			...(Object.keys(picked).length ? { secrets: picked } : {})
		};
		try {
			const check = await postJson<{ statement: string; challenge: string; reason: string } | null>(
				`${base}/run/confirm`,
				request
			);
			if (!check.ok) {
				message = (check.data as unknown as { message?: string })?.message ?? 'Could not run it.';
				return;
			}
			const confirmation = check.data
				? {
						statement: check.data.statement,
						assertion: await passkeyAssert(fromB64url(check.data.challenge))
					}
				: undefined;
			const done = await postJson<{ message?: string }[] & { message?: string }>(`${base}/run`, {
				...request,
				...(confirmation ? { confirmation } : {})
			});
			if (!done.ok) {
				message = done.data.message ?? 'Could not run it.';
				return;
			}
			toast.push({
				title: `Queued on ${chosen.length} ${chosen.length === 1 ? 'device' : 'devices'}`,
				description: 'Devices pick it up when they next check in.',
				tone: 'success'
			});
			chosen = [];
			await invalidateAll();
		} catch (err) {
			if (!isCancelled(err)) message = err instanceof Error ? err.message : 'Could not run it.';
		} finally {
			busy = false;
		}
	}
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
		<form class="flex flex-col gap-2" onsubmit={run}>
			<fieldset class="flex max-h-40 flex-col gap-1 overflow-y-auto text-[13px]">
				<legend class="sr-only">Devices</legend>
				{#each devices as d (d.id)}
					<label class="flex items-center gap-2">
						<input type="checkbox" value={d.id} bind:group={chosen} />
						<span class="text-fg">{d.hostname}</span>
						<span class="text-fg-subtle">{d.os}</span>
					</label>
				{/each}
			</fieldset>
			<FormRenderer schema={parameters} bind:values idPrefix="run-param" />
			{#if secrets.length}
				<fieldset class="flex flex-col gap-2 text-[13px]">
					<legend class="mb-1 font-semibold text-fg">Secrets</legend>
					{#each secrets as slot (slot.name)}
						<label class="flex flex-col gap-1">
							<span class="font-mono text-fg">{slot.name}</span>
							{#if slot.description}<span class="text-fg-subtle">{slot.description}</span>{/if}
							{#if slot.bound}
								<span class="text-[12px] text-fg-subtle">
									Each device gets its own client's bound item.
									{slot.allowedItems?.length
										? 'For clients without a binding, choose one of the allowed items.'
										: 'A device whose client has no binding stops the run.'}
								</span>
							{/if}
							{#if !slot.bound || slot.allowedItems?.length}
								<select
									bind:value={filled[slot.name]}
									aria-label="Vault item for {slot.name}"
									class="rounded-control border border-border-strong bg-surface px-2 py-1.5 text-fg"
								>
									<option value={undefined}>
										{slot.bound ? 'No item for clients without a binding' : 'Choose a vault item…'}
									</option>
									{#each choicesFor(slot) as item (item.id)}
										<option value={item.id}>{item.name} · {item.orgName}</option>
									{/each}
								</select>
							{/if}
							{#if slot.allowedItems?.length}
								<span class="text-[12px] text-fg-subtle">
									This version allows only {slot.allowedItems.length}
									{slot.allowedItems.length === 1 ? 'item' : 'items'} here.
								</span>
							{/if}
						</label>
					{/each}
					{#if vaultItems.length === 0}
						<p class="text-fg-subtle">
							No vault items you can see. Add one in the Vault, or ask for access to it.
						</p>
					{/if}
					<p class="text-[12px] text-fg-subtle">
						You need permission to reveal each item. An item must belong to the device's own client
						or to the provider. Each device gets the values encrypted to its own key.
					</p>
				</fieldset>
			{/if}
			<label class="flex items-center gap-2 text-[13px] text-fg-muted">
				Timeout (seconds)
				<input
					type="number"
					min="1"
					max="3600"
					bind:value={timeout}
					class="w-24 rounded-control border border-border-strong bg-surface px-2 py-1 text-fg"
				/>
			</label>
			<div>
				<Button
					size="sm"
					type="submit"
					disabled={chosen.length === 0 || busy || missing.length > 0}
				>
					Run on {chosen.length || ''}
					{chosen.length === 1 ? 'Device' : 'Devices'}
				</Button>
			</div>
			<p class="text-[12px] text-fg-subtle">
				Each device checks the approvals, the policy and the parameters itself before it runs
				anything. More than 25 devices, or several clients, asks for your passkey.
			</p>
			{#if message}<p class="text-[13px] text-danger" role="alert">{message}</p>{/if}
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

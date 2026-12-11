<script lang="ts">
	/**
	 * Standing approvals for the Huxley agent (§6.10.5.4): a person's passkey,
	 * ahead of time, lets this workflow's published version run scripts on
	 * more devices or clients than the blast-radius guard allows without a
	 * person present.
	 */
	import { enhance } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import { Badge, Button, toast } from '@usehuxley/ui';
	import { fromB64url, passkeyAssert } from '#lib/agent-crypto.ts';
	import { isCancelled, postJson } from '#lib/passkey.ts';
	import type { components } from '@usehuxley/api-client';

	type Standing = components['schemas']['StandingView'];
	let { list, workflowId }: { list: Standing[]; workflowId: string } = $props();

	let maxDevices = $state(100);
	let maxClients = $state(1);
	let days = $state(90);
	let busy = $state(false);
	let message = $state('');
	const live = (s: Standing) => !s.revokedAt && s.current && new Date(s.expiresAt) > new Date();

	async function approve(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		message = '';
		const base = `/workflows/${workflowId}/standing`;
		const request = { maxDevices, maxClients, days };
		try {
			const challenge = await postJson<{ statement: string; challenge: string; message?: string }>(
				`${base}/confirm`,
				request
			);
			if (!challenge.ok) {
				message = challenge.data.message ?? 'Could not start it.';
				return;
			}
			const assertion = await passkeyAssert(fromB64url(challenge.data.challenge));
			const done = await postJson<{ message?: string }>(base, {
				...request,
				confirmation: { statement: challenge.data.statement, assertion }
			});
			if (!done.ok) {
				message = done.data.message ?? 'Could not save it.';
				return;
			}
			toast.push({ title: 'Standing approval saved', tone: 'success' });
			await invalidateAll();
		} catch (err) {
			if (!isCancelled(err)) message = err instanceof Error ? err.message : 'Could not save it.';
		} finally {
			busy = false;
		}
	}
</script>

<section class="flex flex-col gap-2" aria-label="Agent standing approvals">
	<h3 class="text-[11.5px] font-bold tracking-[0.08em] text-fg-subtle uppercase">
		Agent standing approvals
	</h3>
	<p class="text-[13px] text-fg-muted">
		Runs on more than 25 devices, or several clients, need a person's passkey. Scheduled and
		triggered runs have nobody to ask, so approve this version's limits ahead of time.
	</p>
	{#if list.length}
		<ul class="flex flex-col gap-1.5 text-[13px]">
			{#each list as s (s.id)}
				<li class="flex flex-wrap items-center gap-2">
					<span class="text-fg">
						v{s.workflowVersion}: up to {s.maxDevices} devices, {s.maxClients}
						{s.maxClients === 1 ? 'client' : 'clients'}
					</span>
					{#if s.revokedAt}<Badge tone="neutral">Revoked</Badge>
					{:else if !s.current}<Badge tone="warning">Older version</Badge>
					{:else if !live(s)}<Badge tone="neutral">Expired</Badge>
					{:else}<Badge tone="success">
							Until {new Date(s.expiresAt).toLocaleDateString()}
						</Badge>{/if}
					{#if live(s)}
						<form method="POST" action="?/revokeStanding" use:enhance class="ml-auto">
							<input type="hidden" name="id" value={s.id} />
							<button type="submit" class="text-[12.5px] font-semibold text-danger hover:underline">
								Revoke
							</button>
						</form>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
	<form class="flex flex-col gap-2 text-[13px]" onsubmit={approve}>
		<div class="flex flex-wrap gap-3">
			<label class="flex items-center gap-1.5 text-fg-muted">
				Devices
				<input
					type="number"
					min="1"
					max="1000"
					bind:value={maxDevices}
					class="w-20 rounded-control border border-border-strong bg-surface px-2 py-1 text-fg"
				/>
			</label>
			<label class="flex items-center gap-1.5 text-fg-muted">
				Clients
				<input
					type="number"
					min="1"
					max="1000"
					bind:value={maxClients}
					class="w-16 rounded-control border border-border-strong bg-surface px-2 py-1 text-fg"
				/>
			</label>
			<label class="flex items-center gap-1.5 text-fg-muted">
				Days
				<input
					type="number"
					min="1"
					max="365"
					bind:value={days}
					class="w-16 rounded-control border border-border-strong bg-surface px-2 py-1 text-fg"
				/>
			</label>
		</div>
		<div>
			<Button size="sm" type="submit" disabled={busy}>
				{busy ? 'Waiting for Your Passkey…' : 'Approve with My Passkey'}
			</Button>
		</div>
		{#if message}<p class="text-danger" role="alert">{message}</p>{/if}
	</form>
</section>

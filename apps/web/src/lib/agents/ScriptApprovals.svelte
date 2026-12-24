<script lang="ts">
	/**
	 * A script version's approvals for the Huxley Agent (§6.10.3.3): who
	 * approved this exact version, how many the policy asks for, and an
	 * Approve button that signs with the approver's passkey and ML-DSA-87
	 * key in one touch.
	 */
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Badge, Button } from '@usehuxley/ui';
	import { ShieldCheck } from '@lucide/svelte';
	import { approveStatement, type ApprovalTarget } from '#lib/agent-crypto.ts';
	import { isCancelled, postJson } from '#lib/passkey.ts';
	import type { components } from '@usehuxley/api-client';

	type State = components['schemas']['ScriptApprovalState'];
	let {
		state: approvals,
		scriptId,
		userId,
		canApprove,
		vaultItems = []
	}: {
		state: State;
		scriptId: string;
		userId: string;
		canApprove: boolean;
		/** Vault items you can see, to name the ones a slot is limited to. */
		vaultItems?: { id: string; name: string; orgName: string }[];
	} = $props();
	const itemLabel = (id: string) => {
		const item = vaultItems.find((i) => i.id === id);
		return item ? `${item.name} · ${item.orgName}` : `Vault item ${id}`;
	};
	let limited = $derived(Object.entries(approvals.statement.secretItems ?? {}));

	let counting = $derived(approvals.approvals.filter((a) => !a.revoked).length);
	let mine = $derived(approvals.approvals.some((a) => a.userId === userId && !a.revoked));
	let isAuthor = $derived(approvals.authorId === userId);
	let busy = $state(false);
	let message = $state('');

	async function approve() {
		if (!approvals.me) return;
		busy = true;
		message = '';
		try {
			const body = await approveStatement(approvals as unknown as ApprovalTarget);
			const { ok, data } = await postJson<{ message?: string }>(
				`/scripts/${scriptId}/versions/${approvals.statement.version}/approve`,
				body
			);
			if (!ok) message = data.message ?? 'Could not approve it.';
			else await invalidateAll();
		} catch (e) {
			if (!isCancelled(e)) message = e instanceof Error ? e.message : 'Could not approve it.';
		} finally {
			busy = false;
		}
	}
</script>

<section class="flex flex-col gap-2" aria-label="Agent approvals">
	<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">
		Agent approvals · version {approvals.statement.version}
	</h3>
	<p class="text-[13px] text-fg-muted">
		Devices run this version only with {approvals.required}
		{approvals.required === 1 ? 'approval' : 'approvals'} signed by approvers in the org root's policy.
		<Badge tone={counting >= approvals.required ? 'success' : 'warning'}>
			{counting} of {approvals.required}
		</Badge>
	</p>
	{#if approvals.approvals.length}
		<ul class="flex flex-col gap-1 text-[13px]">
			{#each approvals.approvals as a (a.id)}
				<li class="flex items-center gap-2 {a.revoked ? 'text-fg-subtle line-through' : 'text-fg'}">
					<ShieldCheck size={14} class={a.postQuantum ? 'text-success' : 'text-warning'} />
					<span>{a.approverName}</span>
					<span class="text-fg-subtle">{new Date(a.createdAt).toLocaleDateString()}</span>
					{#if !a.postQuantum}<Badge tone="warning">Classical only</Badge>{/if}
				</li>
			{/each}
		</ul>
	{/if}
	<p class="font-mono text-[11.5px] break-all text-fg-subtle" title="SHA-384 of the source">
		source {approvals.statement.sourceSha384}
	</p>
	{#if approvals.statement.secrets?.length}
		<p class="text-[13px] text-fg-muted">
			Approving it lets runs fill these secrets from the vault:
			<span class="font-mono text-fg">{approvals.statement.secrets.join(', ')}</span>
		</p>
		{#if approvals.statement.boundSecrets?.length}
			<p class="text-[13px] text-fg-muted" aria-label="Bound secrets">
				Bound per client (each client's signed binding names the item):
				<span class="font-mono text-fg">{approvals.statement.boundSecrets.join(', ')}</span>
			</p>
		{/if}
		{#if limited.length}
			<ul class="flex flex-col gap-1 text-[13px] text-fg-muted" aria-label="Allowed vault items">
				{#each limited as [slot, ids] (slot)}
					<li>
						<span class="font-mono text-fg">{slot}</span> only from
						{ids.map(itemLabel).join(', ')}
					</li>
				{/each}
			</ul>
		{/if}
	{/if}
	{#if canApprove && !mine}
		{#if !approvals.me}
			<p class="text-[13px] text-fg-muted">
				To approve, <a
					class="font-semibold text-accent hover:underline"
					href={resolve('/(app)/settings/agents')}
				>
					enrol as an approver
				</a>.
			</p>
		{:else if approvals.cliOnly}
			<p class="text-[13px] text-fg-muted">
				The org root's policy needs this script approved in the CLI, with your security key:
			</p>
			<pre
				class="font-mono text-[11.5px] break-all whitespace-pre-wrap text-fg">huxley agent approve script {scriptId} --version {approvals
					.statement.version}</pre>
		{:else if isAuthor && !approvals.authorMayApprove}
			<p class="text-[13px] text-fg-muted">You wrote this version, so someone else approves it.</p>
		{:else}
			<div>
				<Button size="sm" onclick={approve} disabled={busy}>
					<ShieldCheck size={15} />
					{busy ? 'Waiting for Your Passkey…' : `Approve Version ${approvals.statement.version}`}
				</Button>
			</div>
			<p class="text-[12px] text-fg-subtle">
				Your passkey signs this exact source and its parameters, and unlocks your post-quantum key,
				which signs them too.
			</p>
		{/if}
	{/if}
	{#if message}<p class="text-[13px] text-danger" role="alert">{message}</p>{/if}
</section>

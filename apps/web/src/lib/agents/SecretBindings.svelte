<script lang="ts">
	/**
	 * Signed per-client secret bindings (sc-229): which vault item fills a
	 * script's bound secret on each client's devices. Approvers sign each
	 * binding with their passkey and post-quantum key, as they sign script
	 * versions, and devices check it. Lists them (for one script, or for
	 * an organization's clients), binds a new item, approves and revokes.
	 */
	import { invalidateAll } from '$app/navigation';
	import { Badge, Button, toast } from '@usehuxley/ui';
	import { ShieldCheck } from '@lucide/svelte';
	import { approveStatement, type ApprovalTarget } from '#lib/agent-crypto.ts';
	import { isCancelled, postJson } from '#lib/passkey.ts';
	import type { components } from '@usehuxley/api-client';

	type Binding = components['schemas']['AgentSecretBinding'];
	type State = components['schemas']['AgentSecretBindingState'];
	let {
		bindings,
		scripts = [],
		orgs = [],
		vaultItems = [],
		providerOrgId = null,
		canApprove,
		myApproverId = null,
		showScript = false,
		label = 'Secret bindings'
	}: {
		bindings: Binding[];
		/** Scripts whose published version binds secrets, to bind for. */
		scripts?: { id: string; name: string; slots: string[] }[];
		/** Organizations whose devices a binding may be for. */
		orgs?: { id: string; name: string }[];
		/** Vault items with a secret that you can see. */
		vaultItems?: { id: string; name: string; orgId: string; orgName: string }[];
		providerOrgId?: string | null;
		/** agent:approve: may bind, approve and revoke. */
		canApprove: boolean;
		/** Your approver key's ID, to know what you've approved. */
		myApproverId?: string | null;
		/** Name the script on each binding (lists across scripts). */
		showScript?: boolean;
		label?: string;
	} = $props();

	const base = '/settings/agents/bindings';
	let busy = $state<string | null>(null);
	let message = $state('');
	let cliCommand = $state('');

	const live = (b: Binding) => b.approvals.filter((a) => !a.revoked);
	const ownApprovals = (b: Binding) => live(b).filter((a) => a.clientOrgId === b.orgId).length;
	const mine = (b: Binding) =>
		myApproverId !== null && live(b).some((a) => a.approverId === myApproverId);
	const STATUS: Record<string, { label: string; tone: 'success' | 'warning' | 'neutral' }> = {
		active: { label: 'Active', tone: 'success' },
		pending: { label: 'Waiting for Approvals', tone: 'warning' },
		revoked: { label: 'Revoked', tone: 'neutral' }
	};

	// Binding a new item.
	let scriptId = $state('');
	let slot = $state('');
	let orgId = $state('');
	let itemId = $state('');
	let script = $derived(scripts.find((s) => s.id === scriptId) ?? scripts[0]);
	let slotChoice = $derived(script?.slots.includes(slot) ? slot : (script?.slots[0] ?? ''));
	// The client's own items, or the provider's.
	let itemChoices = $derived(
		vaultItems.filter((i) => orgId && (i.orgId === orgId || i.orgId === providerOrgId))
	);

	async function bind(e: SubmitEvent) {
		e.preventDefault();
		if (!script) return;
		busy = 'new';
		message = '';
		const done = await postJson<{ message?: string }>(`${base}/create`, {
			scriptId: script.id,
			slot: slotChoice,
			orgId,
			itemId
		});
		busy = null;
		if (!done.ok) {
			message = done.data.message ?? 'Could not bind it.';
			return;
		}
		itemId = '';
		toast.push({
			title: 'Bound',
			description: 'It counts once enough approvers approve it.',
			tone: 'success'
		});
		await invalidateAll();
	}

	async function approve(b: Binding) {
		busy = b.id;
		message = '';
		cliCommand = '';
		try {
			const res = await fetch(`${base}/${b.id}/approve`);
			const state = (await res.json()) as State & { message?: string };
			if (!res.ok) {
				message = state.message ?? 'Could not load the binding.';
				return;
			}
			if (!state.me) {
				message = 'Enrol as an approver in Settings → Huxley Agent first.';
				return;
			}
			if (state.cliOnly) {
				cliCommand = `huxley agent approve binding ${b.id}`;
				return;
			}
			const body = await approveStatement({
				statementBytes: state.binding.statementBytes,
				digest: state.binding.digest,
				rpId: state.rpId,
				prfSalt: state.prfSalt,
				me: state.me
			} as unknown as ApprovalTarget);
			const done = await postJson<{ message?: string }>(`${base}/${b.id}/approve`, body);
			if (!done.ok) message = done.data.message ?? 'Could not approve it.';
			else await invalidateAll();
		} catch (err) {
			if (!isCancelled(err)) message = err instanceof Error ? err.message : 'Could not approve it.';
		} finally {
			busy = null;
		}
	}

	async function revoke(b: Binding) {
		busy = b.id;
		message = '';
		const done = await postJson<{ message?: string }>(`${base}/${b.id}/revoke`);
		busy = null;
		if (!done.ok) {
			message = done.data.message ?? 'Could not revoke it.';
			return;
		}
		toast.push({
			title: 'Revoked',
			description: 'Runs stop using it now; devices refuse it once the next policy is signed.',
			tone: 'success'
		});
		await invalidateAll();
	}
</script>

<section class="flex flex-col gap-2" aria-label={label}>
	<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">{label}</h3>
	<p class="text-[13px] text-fg-muted">
		A bound secret is filled on each client's devices from the vault item that client's binding
		names. Approvers sign each binding; devices check it.
	</p>
	{#if bindings.length === 0}
		<p class="text-[13px] text-fg-subtle">No bindings yet.</p>
	{:else}
		<ul class="flex flex-col gap-2 text-[13px]" aria-label="Bindings">
			{#each bindings as b (b.id)}
				{@const status = STATUS[b.status] ?? STATUS.pending}
				<li
					class="flex flex-col gap-1 rounded-card border border-border p-2 {b.status === 'revoked'
						? 'opacity-70'
						: ''}"
				>
					<div class="flex flex-wrap items-center gap-2">
						<span class="font-semibold text-fg">{b.orgName}</span>
						<Badge tone={status.tone}>{status.label}</Badge>
					</div>
					<p class="text-fg-muted">
						{#if showScript}<span class="text-fg">{b.scriptName}</span> ·{/if}
						<span class="font-mono text-fg">{b.slot}</span> from
						<span class="text-fg">{b.itemName}</span>
					</p>
					{#if b.status === 'pending'}
						<p class="text-[12px] text-fg-subtle">
							{live(b).length} of {b.required}
							{b.required === 1 ? 'approval' : 'approvals'}{#if b.clientRequired > 0}, {ownApprovals(
									b
								)} of {b.clientRequired} from the client's own approvers{/if}.
						</p>
					{:else if b.status === 'revoked'}
						<p class="text-[12px] text-fg-subtle">
							{b.revokedReason === 'replaced' ? 'Replaced by a newer binding' : 'Revoked'}
							{b.revokedAt ? new Date(b.revokedAt).toLocaleDateString() : ''}.
						</p>
					{/if}
					{#if live(b).length}
						<p class="flex flex-wrap items-center gap-1 text-[12px] text-fg-subtle">
							<ShieldCheck size={13} class="text-success" />
							{live(b)
								.map((a) => a.approverName)
								.join(', ')}
						</p>
					{/if}
					{#if canApprove && b.status !== 'revoked'}
						<div class="flex flex-wrap gap-2">
							{#if b.status === 'pending' && !mine(b)}
								<Button size="sm" onclick={() => approve(b)} disabled={busy !== null}>
									<ShieldCheck size={15} />
									{busy === b.id ? 'Waiting for Your Passkey…' : 'Approve'}
								</Button>
							{/if}
							<Button
								size="sm"
								variant="secondary"
								onclick={() => revoke(b)}
								disabled={busy !== null}
								aria-label="Revoke the binding for {b.orgName}"
							>
								Revoke
							</Button>
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
	{#if cliCommand}
		<p class="text-[13px] text-fg-muted">
			The org root's policy needs this script's bindings approved in the CLI, with your security
			key:
		</p>
		<pre class="font-mono text-[11.5px] break-all whitespace-pre-wrap text-fg">{cliCommand}</pre>
	{/if}
	{#if canApprove && scripts.length && orgs.length}
		<form class="flex flex-col gap-2 text-[13px]" onsubmit={bind} aria-label="Bind a vault item">
			<span class="font-semibold text-fg">Bind a Vault Item</span>
			{#if scripts.length > 1}
				<select
					class="rounded-control border border-border-strong bg-surface px-2 py-1.5 text-fg"
					aria-label="Script"
					bind:value={scriptId}
				>
					{#each scripts as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
				</select>
			{/if}
			{#if (script?.slots.length ?? 0) > 1}
				<select
					class="rounded-control border border-border-strong bg-surface px-2 py-1.5 font-mono text-fg"
					aria-label="Secret"
					bind:value={slot}
				>
					{#each script?.slots ?? [] as name (name)}<option value={name}>{name}</option>{/each}
				</select>
			{/if}
			<select
				class="rounded-control border border-border-strong bg-surface px-2 py-1.5 text-fg"
				aria-label="Organization to bind for"
				bind:value={orgId}
			>
				<option value="">For which organization's devices…</option>
				{#each orgs as o (o.id)}<option value={o.id}>{o.name}</option>{/each}
			</select>
			<select
				class="rounded-control border border-border-strong bg-surface px-2 py-1.5 text-fg"
				aria-label="Vault item to bind"
				bind:value={itemId}
				disabled={!orgId}
			>
				<option value="">Choose a vault item…</option>
				{#each itemChoices as item (item.id)}
					<option value={item.id}>{item.name} · {item.orgName}</option>
				{/each}
			</select>
			<div>
				<Button size="sm" type="submit" disabled={!orgId || !itemId || busy !== null}>
					Bind Item
				</Button>
			</div>
			<p class="text-[12px] text-fg-subtle">
				The item must belong to that organization or to the provider. Once approved, it replaces
				that organization's previous binding for the secret.
			</p>
		</form>
	{/if}
	{#if message}<p class="text-[13px] text-danger" role="alert">{message}</p>{/if}
</section>

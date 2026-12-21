<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	/**
	 * One ad-hoc run: exactly what approvers sign (the source, the
	 * parameters, the devices), its approvals, and once it's dispatched, what
	 * each device reported.
	 */
	import { enhance } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card } from '@usehuxley/ui';
	import { ShieldCheck } from '@lucide/svelte';
	import { approveStatement } from '#lib/agent-crypto.ts';
	import { isCancelled, postJson } from '#lib/passkey.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	const s = $derived(data.state);
	const run = $derived(s.run);
	const staff = $derived(s.approvals.filter((a) => !a.revoked && !a.clientOrgId).length);
	const client = $derived(s.approvals.filter((a) => !a.revoked && a.clientOrgId).length);
	const mine = $derived(s.approvals.some((a) => a.userId === data.user.id && !a.revoked));
	const isAuthor = $derived(run.createdBy === data.user.id);
	const canApprove = $derived(data.user.grantedPermissions.includes('agent:approve'));
	let busy = $state(false);
	let message = $state('');

	async function approve() {
		if (!s.me) return;
		busy = true;
		message = '';
		try {
			const body = await approveStatement({
				statementBytes: run.statement,
				digest: run.challenge,
				rpId: s.rpId,
				prfSalt: s.prfSalt,
				me: s.me as never
			});
			const { ok, data: result } = await postJson<{ message?: string }>(
				`/settings/agents/adhoc/${run.id}/approve`,
				body
			);
			if (!ok) message = result.message ?? 'Could not approve it.';
			else await invalidateAll();
		} catch (e) {
			if (!isCancelled(e)) message = e instanceof Error ? e.message : 'Could not approve it.';
		} finally {
			busy = false;
		}
	}

	const RUN_TONE: Record<string, 'success' | 'warning' | 'danger' | 'neutral'> = {
		awaiting_approval: 'warning',
		dispatched: 'success',
		cancelled: 'neutral',
		expired: 'neutral'
	};
	const TASK_TONE: Record<string, 'success' | 'warning' | 'danger' | 'neutral'> = {
		succeeded: 'success',
		running: 'warning',
		failed: 'danger',
		rejected: 'danger',
		timed_out: 'danger'
	};
	let open = $state<string | null>(null);
</script>

<PageTitle title={`${run.title} · Ad-Hoc Scripts`} />

<div class="flex flex-col gap-6">
	<header>
		<p class="text-sm">
			<a class="text-accent hover:underline" href={resolve('/(app)/settings/agents/adhoc')}>
				Ad-Hoc Scripts
			</a>
		</p>
		<h2 class="flex items-center gap-2 text-xl font-semibold text-fg">
			{run.title}
			<Badge tone={RUN_TONE[run.status] ?? 'neutral'}>{run.status.replace('_', ' ')}</Badge>
		</h2>
		<p class="mt-1 text-sm text-fg-muted">
			{run.language === 'python' ? 'Python 3' : 'PowerShell 7'} · as SYSTEM/root · timeout {run.timeoutSecs}s
			· {run.status === 'awaiting_approval' ? 'approve by' : 'valid until'}
			{new Date(run.expiresAt).toLocaleString()}
		</p>
	</header>

	{#if form && 'message' in form && form.message}
		<p class="text-sm text-fg" role="status">{form.message}</p>
	{/if}

	<Card title="What Approvers Sign">
		<div class="flex flex-col gap-3 text-sm">
			<pre
				class="max-h-96 overflow-auto rounded-control bg-surface-sunken p-3 font-mono text-xs"
				aria-label="Script">{run.source}</pre>
			<div>
				<p class="font-medium text-fg">Parameters</p>
				<pre
					class="overflow-x-auto rounded-control bg-surface-sunken p-2 font-mono text-xs"
					aria-label="Parameters">{JSON.stringify(run.parameters, null, 2)}</pre>
			</div>
			<div>
				<p class="font-medium text-fg">
					{data.devices.length}
					{data.devices.length === 1 ? 'device' : 'devices'}
				</p>
				<p class="text-fg-muted">{data.devices.map((d) => d.hostname).join(', ')}</p>
			</div>
		</div>
	</Card>

	<Card title="Approvals">
		<section class="flex flex-col gap-2 text-sm" aria-label="Approvals">
			<p class="text-fg-muted">
				It's sent to the devices once it has {s.required}
				{s.required === 1 ? 'approval' : 'approvals'} from approvers in the org root's policy{#if s.clientRequired}&nbsp;and
					{s.clientRequired} from the client's own approvers{/if}.
				<Badge tone={staff >= s.required ? 'success' : 'warning'}>{staff} of {s.required}</Badge>
				{#if s.clientRequired}
					<Badge tone={client >= s.clientRequired ? 'success' : 'warning'}>
						client {client} of {s.clientRequired}
					</Badge>
				{/if}
			</p>
			{#if s.approvals.length}
				<ul class="flex flex-col gap-1">
					{#each s.approvals as a (a.id)}
						<li
							class="flex items-center gap-2 {a.revoked
								? 'text-fg-subtle line-through'
								: 'text-fg'}"
						>
							<ShieldCheck size={14} class={a.postQuantum ? 'text-success' : 'text-warning'} />
							<span>{a.approverName}</span>
							{#if a.clientOrgId}<Badge tone="neutral">Client</Badge>{/if}
							<span class="text-fg-subtle">{new Date(a.createdAt).toLocaleString()}</span>
						</li>
					{/each}
				</ul>
			{/if}
			{#if run.status === 'awaiting_approval' && canApprove && !mine}
				{#if !s.me}
					<p class="text-fg-muted">
						To approve, <a
							class="font-semibold text-accent hover:underline"
							href={resolve('/(app)/settings/agents')}
						>
							enrol as an approver
						</a>.
					</p>
				{:else if s.cliOnly}
					<p class="text-fg-muted">
						The org root's policy needs ad-hoc runs approved in the CLI, with your security key:
					</p>
					<pre
						class="font-mono text-xs break-all whitespace-pre-wrap text-fg">huxley agent approve adhoc {run.id}</pre>
				{:else if isAuthor && !s.authorMayApprove}
					<p class="text-fg-muted">You wrote this run, so someone else approves it.</p>
				{:else}
					<div>
						<Button size="sm" onclick={approve} disabled={busy}>
							<ShieldCheck size={15} />
							{busy ? 'Waiting for Your Passkey…' : 'Approve This Run'}
						</Button>
					</div>
					<p class="text-[12px] text-fg-subtle">
						Your passkey signs this exact script, these parameters and these devices, once, and
						unlocks your post-quantum key, which signs them too.
					</p>
				{/if}
			{/if}
			{#if message}<p class="text-danger" role="alert">{message}</p>{/if}
			{#if run.status === 'awaiting_approval'}
				<form method="POST" action="?/cancel" use:enhance>
					<Button type="submit" variant="secondary" size="sm">Cancel the Run</Button>
				</form>
			{/if}
		</section>
	</Card>

	{#if s.tasks.length}
		<Card title="Results">
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Results">
				{#each s.tasks as task (task.id)}
					<li class="py-2">
						<button
							type="button"
							class="flex w-full items-center gap-2 text-left"
							onclick={() => (open = open === task.id ? null : task.id)}
						>
							<Badge tone={TASK_TONE[task.status] ?? 'neutral'}>
								{task.status.replace('_', ' ')}
							</Badge>
							<span class="text-fg">{task.hostname}</span>
							{#if task.exitCode !== null && task.exitCode !== undefined}
								<span class="text-fg-subtle">exit {task.exitCode}</span>
							{/if}
						</button>
						{#if open === task.id}
							{#if task.reason}<p class="mt-1 text-fg-muted">{task.reason}</p>{/if}
							{#if task.stdout}
								<pre
									class="mt-1 max-h-64 overflow-auto rounded-control bg-surface-sunken p-2 font-mono text-xs">{task.stdout}</pre>
							{/if}
							{#if task.stderr}
								<pre
									class="mt-1 max-h-64 overflow-auto rounded-control bg-surface-sunken p-2 font-mono text-xs text-danger">{task.stderr}</pre>
							{/if}
						{/if}
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

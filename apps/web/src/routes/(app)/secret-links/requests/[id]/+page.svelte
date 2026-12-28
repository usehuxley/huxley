<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Copy, Download, Eye, EyeOff } from '@lucide/svelte';
	import { Badge, Button, Card, Field, Input, toast } from '@usehuxley/ui';
	import { requestState } from '#lib/secret-links/options.ts';
	import type { PageProps } from './$types';

	type Revealed = {
		text?: string | null;
		file?: { name: string; type: string; data: string } | null;
	};

	let { data }: PageProps = $props();
	let request = $derived(data.request);
	let badge = $derived(requestState(request));
	const when = (s: string) => new Date(s).toLocaleString();

	// What they sent, on screen until you leave or hide it.
	let revealed: Revealed | null = $state(null);
	let fileUrl: string | null = $state(null);
	let name = $state('');
	// Saving takes your own reveal first (sc-378): in this visit, or one the
	// server has on record for you.
	let revealedHere = $state(false);
	let mayStore = $derived(revealedHere || request.revealedByYou);

	function hide() {
		revealed = null;
		if (fileUrl) URL.revokeObjectURL(fileUrl);
		fileUrl = null;
	}

	$effect(() => () => {
		if (fileUrl) URL.revokeObjectURL(fileUrl);
	});

	const revealing: SubmitFunction =
		() =>
		({ result }) => {
			if (result.type === 'success' && result.data && 'revealed' in result.data) {
				hide();
				revealed = result.data.revealed as Revealed;
				revealedHere = true;
				if (revealed.file) {
					const bytes = Uint8Array.from(atob(revealed.file.data), (c) => c.charCodeAt(0));
					fileUrl = URL.createObjectURL(new Blob([bytes], { type: revealed.file.type }));
				}
			} else {
				const back = result.type === 'failure' ? result.data : undefined;
				toast.push({
					title: (back as { message?: string } | undefined)?.message ?? 'Could not reveal it.',
					tone: 'danger'
				});
			}
		};

	const said: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'redirect') {
				toast.push({ title: 'Deleted.', tone: 'success' });
				return;
			}
			if (result.type === 'success') hide();
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			toast.push({
				title: (back as { message?: string } | undefined)?.message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};

	async function copy() {
		if (!revealed?.text) return;
		await navigator.clipboard.writeText(revealed.text);
		toast.push({ title: 'Copied.', tone: 'success' });
	}

	const box =
		'w-full rounded-control border border-border-strong bg-surface-sunken px-3 py-2 font-mono text-sm break-all whitespace-pre-wrap text-fg';
</script>

<PageTitle title="{request.label || 'Secret Request'} · Secret Links" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/secret-links')} class="text-sm text-fg-subtle hover:text-accent">
				Secret Links
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				{request.label || 'Secret Request'}
				<Badge tone={badge.tone}>{badge.label}</Badge>
			</h1>
		</div>
		<div class="ml-auto flex gap-2">
			{#if request.state !== 'closed'}
				<form method="POST" action="?/close" use:enhance={said}>
					<Button type="submit">Close Now</Button>
				</form>
			{/if}
			<form method="POST" action="?/delete" use:enhance={said}>
				<Button type="submit" variant="danger">Delete</Button>
			</form>
		</div>
	</div>

	{#if request.state === 'received'}
		<Card title="Their Answer">
			{#if revealed}
				<div class="flex flex-col gap-3">
					{#if revealed.text}
						<pre class={box} data-testid="secret-request-answer">{revealed.text}</pre>
						<div class="flex gap-2">
							<Button onclick={copy}><Copy size={16} /> Copy</Button>
							<Button variant="ghost" onclick={hide}><EyeOff size={16} /> Hide</Button>
						</div>
					{/if}
					{#if revealed.file && fileUrl}
						<a
							href={fileUrl}
							download={revealed.file.name}
							class="inline-flex items-center gap-2 text-sm font-semibold text-accent hover:underline"
						>
							<Download size={16} /> Download {revealed.file.name}
						</a>
					{/if}
				</div>
			{:else}
				<p class="mb-3 text-sm text-fg-muted">
					Sent {request.receivedAt ? when(request.receivedAt) : ''}{request.hasFile
						? ', with a file'
						: ''}. It’s kept encrypted until you save it to the vault or close the request, and
					deleted {request.keepUntil ? `on ${when(request.keepUntil)}` : 'after a while'} if you don’t.
					Revealing it is logged.
				</p>
				<form method="POST" action="?/reveal" use:enhance={revealing}>
					<Button type="submit" variant="primary"><Eye size={16} /> Reveal</Button>
				</form>
			{/if}
			{#if request.canSave}
				<form
					method="POST"
					action="?/save"
					use:enhance={said}
					class="mt-4 flex flex-wrap items-end gap-3 border-t border-border pt-4"
				>
					{#if request.vaultItemId}
						<p class="text-sm text-fg">
							Save what they sent to
							<strong>{request.vaultItemName ?? 'the vault item'}</strong>: text replaces its secret{request.allowFile
								? ', and a file its file'
								: ''}.
						</p>
					{:else}
						<Field label="Vault item name" for="sr-name" class="min-w-64">
							<Input id="sr-name" name="name" bind:value={name} placeholder={request.label} />
						</Field>
					{/if}
					<div class="flex flex-col gap-1">
						<Button
							type="submit"
							disabled={!mayStore}
							aria-describedby={mayStore ? undefined : 'sr-save-hint'}
						>
							Save to Vault
						</Button>
						{#if !mayStore}
							<p id="sr-save-hint" class="text-xs text-fg-muted">Reveal the answer first.</p>
						{/if}
					</div>
				</form>
			{/if}
		</Card>
	{/if}

	<Card title="Request">
		<dl class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5 text-sm">
			<dt class="text-fg-muted">For</dt>
			<dd class="text-fg">{request.orgName}</dd>
			{#if request.contactName}
				<dt class="text-fg-muted">Only</dt>
				<dd class="text-fg">{request.contactName}, signed in to the portal</dd>
			{/if}
			{#if request.message}
				<dt class="text-fg-muted">Message</dt>
				<dd class="whitespace-pre-wrap text-fg">{request.message}</dd>
			{/if}
			<dt class="text-fg-muted">May send</dt>
			<dd class="text-fg">{request.allowFile ? 'Text or a file' : 'Text'}</dd>
			<dt class="text-fg-muted">{request.closedAt ? 'Closed' : 'Expires'}</dt>
			<dd class="text-fg">{when(request.closedAt ?? request.expiresAt)}</dd>
			{#if request.receivedAt}
				<dt class="text-fg-muted">Answered</dt>
				<dd class="text-fg">
					{when(request.receivedAt)}{request.receivedIp ? ` from ${request.receivedIp}` : ''}
				</dd>
			{/if}
			<dt class="text-fg-muted">Made</dt>
			<dd class="text-fg">{when(request.createdAt)} by {request.createdByName ?? 'someone'}</dd>
			{#if request.ticketId}
				<dt class="text-fg-muted">Ticket</dt>
				<dd>
					<a
						href={resolve('/(app)/tickets/[id]', { id: request.ticketId })}
						class="text-accent hover:underline"
					>
						See the ticket
					</a>
				</dd>
			{/if}
		</dl>
	</Card>
</div>

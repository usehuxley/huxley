<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus, Trash2 } from '@lucide/svelte';
	import { Badge, Button, Dialog, Input, Select, Switch } from '@usehuxley/ui';
	import FieldPlacer from '#lib/signing/FieldPlacer.svelte';
	import type { PlacedField } from '#lib/signing/labels.ts';
	import {
		ENVELOPE_STATUSES,
		RECIPIENT_STATUSES,
		SOURCES,
		VERIFICATIONS,
		envelopeTone,
		label,
		recipientTone,
		when
	} from '#lib/signing/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let env = $derived(data.envelope);
	let draft = $derived(env.status === 'draft');

	type Row = {
		id?: string;
		role: 'signer' | 'cc';
		step: number;
		who: 'user' | 'contact' | 'email';
		userId: string;
		contactId: string;
		name: string;
		email: string;
	};

	const rowsFrom = (e: typeof env): Row[] =>
		e.recipients.map((r) => ({
			id: r.id,
			role: r.role,
			step: r.step,
			who: r.userId ? 'user' : r.contactId ? 'contact' : 'email',
			userId: r.userId ?? '',
			contactId: r.contactId ?? '',
			name: r.name,
			email: r.email
		}));
	const fieldsFrom = (e: typeof env): PlacedField[] =>
		e.fields.map((f) => ({
			party: f.recipientId,
			kind: f.kind,
			page: f.page,
			x: f.x,
			y: f.y,
			width: f.width,
			height: f.height,
			required: f.required,
			label: f.label
		}));

	// Editable copies, reset whenever the envelope reloads.
	let title = $state('');
	let message = $state('');
	let requireCode = $state(false);
	let reminderDays = $state('');
	let expires = $state('');
	let rows: Row[] = $state([]);
	let fields: PlacedField[] = $state([]);
	$effect.pre(() => {
		title = env.title;
		message = env.message;
		requireCode = env.requireCode;
		reminderDays = env.reminderDays ? String(env.reminderDays) : '';
		expires = env.expiresAt ? env.expiresAt.slice(0, 10) : '';
		rows = rowsFrom(env);
		fields = fieldsFrom(env);
	});

	let details = $derived(
		JSON.stringify({
			title,
			message,
			requireCode,
			reminderDays: reminderDays ? Number(reminderDays) : 0,
			expiresAt: expires ? new Date(`${expires}T23:59:59`).toISOString() : null
		})
	);
	let recipients = $derived(
		JSON.stringify(
			rows.map((r) => ({
				id: r.id,
				role: r.role,
				step: r.step,
				userId: r.who === 'user' ? r.userId || null : null,
				contactId: r.who === 'contact' ? r.contactId || null : null,
				name: r.who === 'email' ? r.name : null,
				email: r.who === 'email' ? r.email : null
			}))
		)
	);
	let fieldPayload = $derived(
		JSON.stringify(
			fields.map((f) => ({
				recipientId: f.party,
				kind: f.kind,
				page: f.page,
				x: f.x,
				y: f.y,
				width: f.width,
				height: f.height,
				required: f.required,
				label: f.label
			}))
		)
	);
	let savedRecipients = $derived(JSON.stringify(rowsFrom(env)) === JSON.stringify(rows));
	let savedFields = $derived(JSON.stringify(fieldsFrom(env)) === JSON.stringify(fields));
	let signers = $derived(env.recipients.filter((r) => r.role === 'signer'));
	let parties = $derived(signers.map((r) => ({ key: r.id, name: r.name })));

	let busy = $state(false);
	let voiding = $state(false);
	let saving = $state(false);
	let deleting = $state(false);
	let sending = $state(false);

	const working = () => {
		busy = true;
		return async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) => {
			await update({ reset: false });
			busy = false;
			voiding = saving = deleting = sending = false;
		};
	};

	const documentUrl = $derived(resolve('/(app)/signing/[id]/document', { id: env.id }));
	const nextStep = () => Math.max(1, ...rows.map((r) => r.step));
</script>

<PageTitle title="{env.title} · Signing" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-start gap-4">
		<div class="min-w-0">
			<a href={resolve('/(app)/signing')} class="text-xs font-semibold text-accent hover:underline">
				Signing
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{env.title}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<Badge tone={envelopeTone(env.status)}>{label(ENVELOPE_STATUSES, env.status)}</Badge>
				{env.orgName} · {SOURCES[env.sourceKind] ?? env.sourceKind} · {env.documentName}
			</p>
		</div>
		<div class="ml-auto flex flex-wrap gap-2">
			{#if draft && data.canSend}
				<Button variant="danger" onclick={() => (deleting = true)}>Delete Draft</Button>
				<Button
					variant="primary"
					disabled={busy || signers.length === 0 || !savedRecipients || !savedFields}
					onclick={() => (sending = true)}
				>
					Send for Signature
				</Button>
			{:else}
				<Button href={documentUrl} data-sveltekit-reload>Original</Button>
				{#if env.sealedAt}
					<Button
						href={resolve('/(app)/signing/[id]/final', { id: env.id })}
						data-sveltekit-reload
						variant="primary"
					>
						Signed Copy
					</Button>
					<Button
						href={resolve('/(app)/signing/[id]/certificate', { id: env.id })}
						data-sveltekit-reload
					>
						Certificate
					</Button>
				{/if}
				{#if data.canSend}
					{#if env.status === 'sent'}
						<form method="POST" action="?/remind" use:enhance={working}>
							<Button type="submit" disabled={busy}>Remind</Button>
						</form>
						<Button variant="danger" onclick={() => (voiding = true)}>Void</Button>
					{/if}
					{#if env.status === 'completed' && !env.sealedAt}
						<form method="POST" action="?/reseal" use:enhance={working}>
							<Button type="submit" disabled={busy}>Try Sealing Again</Button>
						</form>
					{/if}
					<form method="POST" action="?/copy" use:enhance={working}>
						<Button type="submit" disabled={busy}>Copy</Button>
					</form>
				{/if}
			{/if}
			{#if data.canTemplate}
				<Button onclick={() => (saving = true)}>Save as Template</Button>
			{/if}
		</div>
	</div>

	{#if form && 'message' in form && form.message}
		<p class="rounded-card bg-surface-sunken px-4 py-2 text-sm text-fg" role="status">
			{form.message}
		</p>
	{/if}
	{#if env.sealError && !env.sealedAt}
		<p class="rounded-card bg-warning-soft px-4 py-2 text-sm text-fg" role="alert">
			Sealing hasn’t worked yet: {env.sealError}. Huxley keeps trying.
		</p>
	{/if}
	{#if env.status === 'voided' && env.voidReason}
		<p class="text-sm text-fg-muted">Voided: {env.voidReason}</p>
	{/if}

	{#if draft && data.canSend}
		<section class="grid gap-4 rounded-card border border-border bg-surface p-5 lg:grid-cols-2">
			<h2 class="text-base font-bold text-fg lg:col-span-2">Details</h2>
			<label class="flex flex-col gap-1 text-sm font-medium text-fg">
				Title
				<Input bind:value={title} maxlength={200} />
			</label>
			<div class="grid grid-cols-2 gap-3">
				<label class="flex flex-col gap-1 text-sm font-medium text-fg">
					Remind every (days)
					<Input type="number" min="0" max="30" bind:value={reminderDays} placeholder="Never" />
				</label>
				<label class="flex flex-col gap-1 text-sm font-medium text-fg">
					Sign by
					<Input type="date" bind:value={expires} />
				</label>
			</div>
			<label class="flex flex-col gap-1 text-sm font-medium text-fg lg:col-span-2">
				Message
				<textarea
					bind:value={message}
					rows={3}
					maxlength={4000}
					class="rounded-control border border-border bg-surface px-3 py-2 text-sm text-fg"
					placeholder="Shown in the email and on the signing page"></textarea>
			</label>
			<label class="flex items-center gap-3 text-sm text-fg">
				<Switch bind:checked={requireCode} />
				Ask signers for an emailed code
			</label>
			<form method="POST" action="?/details" class="flex justify-end" use:enhance={working}>
				<input type="hidden" name="payload" value={details} />
				<Button type="submit" disabled={busy}>Save Details</Button>
			</form>
		</section>

		<section class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5">
			<div class="flex items-center justify-between">
				<h2 class="text-base font-bold text-fg">Recipients</h2>
				<Button
					size="sm"
					onclick={() =>
						(rows = [
							...rows,
							{
								role: 'signer',
								step: nextStep(),
								who: 'email',
								userId: '',
								contactId: '',
								name: '',
								email: ''
							}
						])}
				>
					<Plus size={14} /> Add Recipient
				</Button>
			</div>
			<p class="text-xs text-fg-muted">
				Everyone in a step is emailed at once; the next step starts when they’ve all signed. CC
				recipients get the signed copy.
			</p>
			{#each rows as r, i (i)}
				<div class="flex flex-wrap items-end gap-2 border-t border-border pt-3">
					<label class="flex w-16 flex-col gap-1 text-xs font-bold text-fg-subtle">
						Step
						<Input type="number" min="1" max="20" bind:value={r.step} />
					</label>
					<div class="flex w-28 flex-col gap-1 text-xs font-bold text-fg-subtle">
						<label for="recipient-{i}-role">Role</label>
						<Select
							id="recipient-{i}-role"
							bind:value={r.role}
							options={[
								{ value: 'signer', label: 'Signer' },
								{ value: 'cc', label: 'CC' }
							]}
						/>
					</div>
					<div class="flex w-40 flex-col gap-1 text-xs font-bold text-fg-subtle">
						<label for="recipient-{i}-who">Who</label>
						<Select
							id="recipient-{i}-who"
							bind:value={r.who}
							options={[
								{ value: 'contact', label: 'A contact' },
								{ value: 'user', label: 'Staff' },
								{ value: 'email', label: 'Someone else' }
							]}
						/>
					</div>
					{#if r.who === 'user'}
						<div class="flex min-w-60 flex-1 flex-col gap-1 text-xs font-bold text-fg-subtle">
							<label for="recipient-{i}-user">Person</label>
							<Select
								id="recipient-{i}-user"
								bind:value={r.userId}
								options={data.users}
								placeholder="Choose…"
							/>
						</div>
					{:else if r.who === 'contact'}
						<div class="flex min-w-60 flex-1 flex-col gap-1 text-xs font-bold text-fg-subtle">
							<label for="recipient-{i}-contact">Contact</label>
							<Select
								id="recipient-{i}-contact"
								bind:value={r.contactId}
								options={data.contacts}
								placeholder="Choose…"
							/>
						</div>
					{:else}
						<label class="flex min-w-40 flex-1 flex-col gap-1 text-xs font-bold text-fg-subtle">
							Name
							<Input bind:value={r.name} maxlength={200} />
						</label>
						<label class="flex min-w-48 flex-1 flex-col gap-1 text-xs font-bold text-fg-subtle">
							Email
							<Input type="email" bind:value={r.email} maxlength={320} />
						</label>
					{/if}
					<Button
						size="sm"
						variant="ghost"
						aria-label="Remove recipient"
						onclick={() => (rows = rows.filter((_, j) => j !== i))}
					>
						<Trash2 size={14} />
					</Button>
				</div>
			{/each}
			<form method="POST" action="?/recipients" class="flex justify-end" use:enhance={working}>
				<input type="hidden" name="payload" value={recipients} />
				<Button type="submit" variant={savedRecipients ? 'secondary' : 'primary'} disabled={busy}>
					Save Recipients
				</Button>
			</form>
		</section>

		<section class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5">
			<div class="flex items-center justify-between">
				<h2 class="text-base font-bold text-fg">Fields</h2>
				<form method="POST" action="?/fields" use:enhance={working}>
					<input type="hidden" name="payload" value={fieldPayload} />
					<Button type="submit" variant={savedFields ? 'secondary' : 'primary'} disabled={busy}>
						Save Fields
					</Button>
				</form>
			</div>
			{#if !savedRecipients}
				<p class="text-sm text-fg-muted">Save the recipients to place their fields.</p>
			{/if}
			<FieldPlacer src={documentUrl} {parties} bind:fields />
		</section>
	{:else}
		<section class="overflow-x-auto rounded-card border border-border bg-surface">
			<table class="w-full text-left text-sm" aria-label="Recipients">
				<thead class="border-b border-border text-xs font-bold text-fg-subtle">
					<tr>
						<th scope="col" class="px-4 py-2.5">Step</th>
						<th scope="col" class="px-4 py-2.5">Recipient</th>
						<th scope="col" class="px-4 py-2.5">Status</th>
						<th scope="col" class="px-4 py-2.5">Signed</th>
						<th scope="col" class="px-4 py-2.5">Verified By</th>
						<th scope="col" class="px-4 py-2.5">From</th>
					</tr>
				</thead>
				<tbody>
					{#each env.recipients as r (r.id)}
						<tr class="border-b border-border last:border-0">
							<td class="px-4 py-2.5 text-fg-muted">{r.step}</td>
							<td class="px-4 py-2.5">
								<span class="font-semibold text-fg">{r.name}</span>
								<span class="block text-xs text-fg-subtle">
									{r.email}{r.role === 'cc' ? ' · CC' : ''}
								</span>
							</td>
							<td class="px-4 py-2.5">
								{#if r.role === 'signer'}
									<Badge tone={recipientTone(r.status)}>
										{label(RECIPIENT_STATUSES, r.status)}
									</Badge>
								{/if}
								{#if r.declineReason}<span class="block text-xs text-fg-muted">
										{r.declineReason}
									</span>{/if}
							</td>
							<td class="px-4 py-2.5 text-fg-muted">{when(r.signedAt)}</td>
							<td class="px-4 py-2.5 text-fg-muted">
								{r.verifiedBy ? (VERIFICATIONS[r.verifiedBy] ?? r.verifiedBy) : ''}
							</td>
							<td class="px-4 py-2.5 font-mono text-xs text-fg-muted">{r.ip ?? ''}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>

		<section class="flex flex-col gap-3">
			<h2 class="text-base font-bold text-fg">Document</h2>
			<FieldPlacer src={documentUrl} {parties} fields={fieldsFrom(env)} readonly />
		</section>

		{#if data.trail}
			<section class="flex flex-col gap-3">
				<div class="flex items-center gap-3">
					<h2 class="text-base font-bold text-fg">Audit Trail</h2>
					<Badge tone={data.trail.valid ? 'success' : 'danger'}>
						{data.trail.valid ? 'Chain Intact' : 'Chain Broken'}
					</Badge>
				</div>
				<div class="overflow-x-auto rounded-card border border-border bg-surface">
					<table class="w-full text-left text-sm" aria-label="Audit trail">
						<thead class="border-b border-border text-xs font-bold text-fg-subtle">
							<tr>
								<th scope="col" class="px-4 py-2.5">When</th>
								<th scope="col" class="px-4 py-2.5">What</th>
								<th scope="col" class="px-4 py-2.5">Who</th>
								<th scope="col" class="px-4 py-2.5">From</th>
							</tr>
						</thead>
						<tbody>
							{#each data.trail.events as ev (ev.seq)}
								<tr class="border-b border-border last:border-0">
									<td class="px-4 py-2 whitespace-nowrap text-fg-muted">{when(ev.at)}</td>
									<td class="px-4 py-2 text-fg">{ev.kind.replaceAll('_', ' ')}</td>
									<td class="px-4 py-2 text-fg-muted">
										{ev.recipientName ?? ev.actorName ?? 'Huxley'}
									</td>
									<td class="px-4 py-2 font-mono text-xs text-fg-muted">{ev.ip ?? ''}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
				<p class="font-mono text-xs break-all text-fg-subtle">Trail hash: {data.trail.head}</p>
			</section>
		{/if}
	{/if}
</div>

<Dialog
	bind:open={sending}
	title="Send for Signature"
	description="Everyone in the first step is emailed now."
>
	<form method="POST" action="?/send" class="flex justify-end gap-2" use:enhance={working}>
		<Button variant="secondary" onclick={() => (sending = false)}>Cancel</Button>
		<Button type="submit" variant="primary" disabled={busy}>Send</Button>
	</form>
</Dialog>

<Dialog bind:open={deleting} title="Delete Draft" description="This can’t be undone.">
	<form method="POST" action="?/delete" class="flex justify-end gap-2" use:enhance={working}>
		<Button variant="secondary" onclick={() => (deleting = false)}>Cancel</Button>
		<Button type="submit" variant="danger" disabled={busy}>Delete</Button>
	</form>
</Dialog>

<Dialog
	bind:open={voiding}
	title="Void Envelope"
	description="Its links stop working, and everyone still due to sign is told why."
>
	<form method="POST" action="?/void" class="flex flex-col gap-3" use:enhance={working}>
		<label class="flex flex-col gap-1 text-sm font-medium text-fg">
			Reason
			<Input name="reason" required maxlength={1000} />
		</label>
		<div class="flex justify-end gap-2">
			<Button variant="secondary" onclick={() => (voiding = false)}>Cancel</Button>
			<Button type="submit" variant="danger" disabled={busy}>Void</Button>
		</div>
	</form>
</Dialog>

<Dialog
	bind:open={saving}
	title="Save as Template"
	description="Its document, signers (as roles) and fields."
>
	<form method="POST" action="?/saveTemplate" class="flex flex-col gap-3" use:enhance={working}>
		<label class="flex flex-col gap-1 text-sm font-medium text-fg">
			Name
			<Input name="name" required maxlength={200} value={env.title} />
		</label>
		<div class="flex justify-end gap-2">
			<Button variant="secondary" onclick={() => (saving = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={busy}>Save</Button>
		</div>
	</form>
</Dialog>

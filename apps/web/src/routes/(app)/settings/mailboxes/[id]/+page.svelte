<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { Badge, Button, Card, toast, Table, Th, TableView } from '@usehuxley/ui';
	import MailboxForm from '#lib/mail/MailboxForm.svelte';
	import { OUTCOMES } from '#lib/mail/form.ts';
	import { ago } from '#lib/tickets/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	let mailbox = $derived(data.mailbox);
	let errors: Record<string, string> = $derived(form?.errors ?? {});
	let postUrl = $derived(`${page.url.origin}/api/v1/mailboxes/${mailbox.id}/messages`);

	const saved: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') toast.push({ title: 'Mailbox saved.', tone: 'success' });
			else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};

	const emailView = new TableView(() => data.emails, {
		received: (email) => email.receivedAt,
		from: (email) => email.fromName ?? email.fromAddress,
		subject: (email) => email.subject,
		outcome: (email) => email.outcome
	});
</script>

<PageTitle title={`${mailbox.name} · Mailboxes · Settings`} />

<div class="flex flex-col gap-6">
	<div>
		<a href={resolve('/(app)/settings/mailboxes')} class="text-sm text-fg-muted hover:text-fg">
			← Mailboxes
		</a>
		<h2 class="mt-2 text-xl font-semibold text-fg">{mailbox.name}</h2>
		<p class="text-sm text-fg-muted">{mailbox.address}</p>
		{#if mailbox.lastError}
			<p role="alert" class="mt-2 text-sm text-danger">
				Last check failed: {mailbox.lastError}
			</p>
		{:else if mailbox.lastCheckedAt}
			<p class="mt-2 text-sm text-fg-muted">Checked {ago(mailbox.lastCheckedAt)}.</p>
		{/if}
	</div>

	<Card title="Recent Email" description="What arrived, and what became of it.">
		{#if data.emails.length === 0}
			<p class="text-sm text-fg-muted">Nothing yet.</p>
		{:else}
			<Table view={emailView} noun="emails" card={false} aria-label="Recent email">
				<thead>
					<tr>
						<Th sort="received">Received</Th>
						<Th sort="from">From</Th>
						<Th sort="subject">Subject</Th>
						<Th sort="outcome">Outcome</Th>
					</tr>
				</thead>
				<tbody>
					{#each emailView.shown as email (email.id)}
						{@const outcome = email.outcome ? OUTCOMES[email.outcome] : null}
						<tr class="border-t align-top">
							<td class="whitespace-nowrap text-fg-muted">
								<time datetime={email.receivedAt}>{ago(email.receivedAt)}</time>
							</td>
							<td class="max-w-48 truncate">{email.fromName ?? email.fromAddress}</td>
							<td class="max-w-72 truncate">{email.subject || '(no subject)'}</td>
							<td>
								{#if outcome}
									<Badge tone={outcome.tone}>{outcome.label}</Badge>
									{#if email.ticketId}
										<a
											data-row-link
											href={resolve('/(app)/tickets/[id]', { id: email.ticketId })}
											class="ml-1"
										>
											{email.outcomeDetail?.replace(/^(opened|added to) /, '')}
										</a>
									{:else if email.outcomeDetail}
										<span class="ml-1 text-fg-muted">{email.outcomeDetail}</span>
									{/if}
								{:else}
									<Badge>Waiting</Badge>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</Table>
		{/if}
	</Card>

	{#if mailbox.kind === 'forward'}
		<Card
			title="Forwarding"
			description="Post each message to this address, as a mail server's forwarding rule or a mail service's inbound webhook would. Use a service account with mailbox:ingest."
		>
			<pre class="overflow-x-auto rounded-control bg-surface-sunken p-3 text-xs"><code
					>curl -X POST {postUrl} \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: message/rfc822" \
  --data-binary @message.eml</code
				></pre>
		</Card>
	{/if}

	<Card title="Settings">
		<form method="POST" action="?/save" class="flex flex-col gap-4" use:enhance={saved}>
			<MailboxForm {mailbox} {errors} types={data.types} queues={data.queues} orgs={data.orgs} />
			<div class="flex justify-between gap-2">
				<Button type="submit" variant="primary">Save</Button>
			</div>
		</form>
	</Card>

	<Card
		title="Archive"
		description="An archived mailbox takes no more mail. Its email and tickets stay."
	>
		<form method="POST" action="?/archive" use:enhance>
			<Button type="submit" variant="danger">Archive Mailbox</Button>
		</form>
	</Card>
</div>

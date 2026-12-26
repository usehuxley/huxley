<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input } from '@usehuxley/ui';
	import {
		EMAIL_STATUSES,
		MEMBER_STATUSES,
		MERGE_FIELDS,
		SEND_STATUSES,
		SKIP_REASONS,
		campaignRef,
		emailTone,
		label
	} from '#lib/marketing/labels.ts';
	import type { SubmitFunction } from '$app/forms';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let e = $derived(data.email);
	let draft = $derived(e.status === 'draft');
	let editable = $derived(draft && data.canManage);
	let errors = $derived<Record<string, string>>(
		(form && 'errors' in form ? form.errors : undefined) ?? {}
	);

	// The browser's offset, so a scheduled time means the time typed here.
	function offset() {
		const minutes = -new Date().getTimezoneOffset();
		const sign = minutes >= 0 ? '+' : '-';
		const abs = Math.abs(minutes);
		return `${sign}${String(Math.floor(abs / 60)).padStart(2, '0')}:${String(abs % 60).padStart(2, '0')}`;
	}
	const scheduling: SubmitFunction = (input) => {
		input.formData.set('offset', offset());
		return toasted()(input);
	};

	const when = (iso: string | null | undefined) => (iso ? new Date(iso).toLocaleString() : '—');
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 font-mono text-sm text-fg';
</script>

<PageTitle title={`${e.subject} · Marketing`} />

<div class="flex flex-col gap-6">
	<header class="flex flex-col gap-2">
		{#if data.campaign}
			<a
				href={resolve('/(app)/marketing/campaigns/[id]', { id: data.campaign.id })}
				class="text-sm text-fg-muted hover:text-accent"
			>
				← {campaignRef(data.campaign.number)} · {data.campaign.name}
			</a>
		{/if}
		<div class="flex flex-wrap items-center gap-3">
			<h1 class="text-2xl font-extrabold tracking-tight text-balance text-fg">{e.subject}</h1>
			<Badge tone={emailTone(e.status)}>{label(EMAIL_STATUSES, e.status)}</Badge>
		</div>
		{#if e.status === 'scheduled'}
			<p class="text-sm text-fg-muted">Goes out {when(e.scheduledAt)}.</p>
		{:else if e.status !== 'draft'}
			<p class="text-sm text-fg-muted">
				Started {when(e.startedAt)}{#if e.finishedAt}, finished {when(e.finishedAt)}{/if}.
			</p>
		{/if}
	</header>

	<div class="grid gap-6 lg:grid-cols-[minmax(0,1fr)_22rem]">
		<div class="flex flex-col gap-6">
			{#if editable}
				<Card
					title="Email"
					description="Write it in Markdown. Merge fields fill in for each person."
				>
					<form method="POST" action="?/save" class="flex flex-col gap-4" use:enhance={toasted()}>
						<input type="hidden" name="version" value={e.version} />
						<Field label="Subject" for="subject" error={errors.subject}>
							<Input id="subject" name="subject" required maxlength={300} value={e.subject} />
						</Field>
						<Field label="Body" for="body" error={errors.body}>
							<textarea id="body" name="body" rows={14} maxlength={100000} class={textarea}
								>{e.body}</textarea
							>
						</Field>
						<p class="text-xs text-fg-muted">
							Merge fields:
							{#each MERGE_FIELDS as f, i (f)}<code class="font-mono">{f}</code>{i <
								MERGE_FIELDS.length - 1
									? ', '
									: ''}{/each}. The unsubscribe link and the footer from Settings → Marketing are
							added to every email.
						</p>
						<fieldset class="flex flex-col gap-2">
							<legend class="mb-1 text-sm font-medium text-fg">Send to members who are</legend>
							<div class="flex flex-wrap gap-x-4 gap-y-2">
								{#each MEMBER_STATUSES.filter((s) => s.value !== 'unsubscribed' && s.value !== 'bounced') as s (s.value)}
									<label class="flex items-center gap-2 text-sm text-fg">
										<input
											type="checkbox"
											name="statuses"
											value={s.value}
											checked={e.statuses.includes(s.value)}
										/>
										{s.label}
									</label>
								{/each}
							</div>
							<p class="text-xs text-fg-muted">
								None ticked: every member who hasn’t unsubscribed or bounced.
							</p>
						</fieldset>
						<div><Button type="submit" variant="primary">Save</Button></div>
					</form>
				</Card>
			{/if}

			<Card
				title="Preview"
				description="As the first member will see it, without the unsubscribe link."
			>
				{#if data.preview}
					<p class="mb-3 text-sm">
						<span class="text-fg-muted">Subject:</span>
						<span class="font-semibold text-fg">{data.preview.subject}</span>
					</p>
					<iframe
						title="Email preview"
						sandbox=""
						srcdoc={data.preview.html}
						class="h-96 w-full rounded-control border border-border bg-white"
					></iframe>
				{:else}
					<p class="text-sm text-fg-muted">No preview.</p>
				{/if}
			</Card>

			{#if !draft}
				<Card title="Recipients">
					{#if data.recipients.length === 0}
						<p class="text-sm text-fg-muted">Worked out when it starts sending.</p>
					{:else}
						<div class="overflow-x-auto">
							<table class="w-full text-left text-sm" aria-label="Recipients">
								<thead class="border-b border-border text-xs text-fg-subtle uppercase">
									<tr>
										<th scope="col" class="px-3 py-2">Contact</th>
										<th scope="col" class="px-3 py-2">Company</th>
										<th scope="col" class="px-3 py-2">Status</th>
										<th scope="col" class="px-3 py-2">Opened</th>
										<th scope="col" class="px-3 py-2">Clicked</th>
									</tr>
								</thead>
								<tbody>
									{#each data.recipients as r (r.contactId)}
										<tr class="border-b border-border last:border-0">
											<td class="px-3 py-2">
												<a
													href={resolve('/(app)/contacts/[id]', { id: r.contactId })}
													class="font-semibold text-fg hover:text-accent"
												>
													{r.name}
												</a>
												{#if r.address}<span class="block text-xs text-fg-subtle">
														{r.address}
													</span>{/if}
											</td>
											<td class="px-3 py-2 text-fg-muted">{r.orgName}</td>
											<td class="px-3 py-2">
												{label(SEND_STATUSES, r.status)}
												{#if r.skipReason}
													<span class="block text-xs text-fg-subtle">
														{label(SKIP_REASONS, r.skipReason)}
													</span>
												{/if}
												{#if r.error}
													<span class="block text-xs text-danger">{r.error}</span>
												{/if}
											</td>
											<td class="px-3 py-2 text-fg-muted">{r.openedAt ? when(r.openedAt) : ''}</td>
											<td class="px-3 py-2 text-fg-muted">
												{r.clickedAt ? when(r.clickedAt) : ''}
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}
				</Card>
			{/if}
		</div>

		<div class="flex flex-col gap-6">
			{#if !draft}
				<Card title="Delivery">
					<dl class="grid grid-cols-[1fr_auto] gap-x-4 gap-y-1.5 text-sm">
						<dt class="text-fg-muted">Recipients</dt>
						<dd class="text-right tabular-nums">{e.recipients}</dd>
						<dt class="text-fg-muted">Sent</dt>
						<dd class="text-right tabular-nums">{e.sent}</dd>
						<dt class="text-fg-muted">Waiting</dt>
						<dd class="text-right tabular-nums">{e.pending}</dd>
						<dt class="text-fg-muted">Skipped</dt>
						<dd class="text-right tabular-nums">{e.skipped}</dd>
						<dt class="text-fg-muted">Bounced</dt>
						<dd class="text-right tabular-nums">{e.bounced}</dd>
						<dt class="text-fg-muted">Failed</dt>
						<dd class="text-right tabular-nums">{e.failed}</dd>
						{#if e.trackOpens}
							<dt class="text-fg-muted">Opened</dt>
							<dd class="text-right tabular-nums">{e.opened}</dd>
						{/if}
						{#if e.trackClicks}
							<dt class="text-fg-muted">Clicked</dt>
							<dd class="text-right tabular-nums">{e.clicked}</dd>
						{/if}
					</dl>
				</Card>
			{/if}

			{#if data.canManage}
				{#if draft}
					<Card title="Send a Test" description="Once, to one address, with [Test] in the subject.">
						<form method="POST" action="?/test" class="flex flex-col gap-3" use:enhance={toasted()}>
							<Field label="To" for="to" hint="Leave empty to send it to yourself.">
								<Input id="to" name="to" type="email" maxlength={320} />
							</Field>
							<div><Button type="submit">Send Test</Button></div>
						</form>
					</Card>
					<Card title="Send" description="Members are checked for consent when it starts.">
						<form
							method="POST"
							action="?/schedule"
							class="flex flex-col gap-3"
							use:enhance={scheduling}
						>
							<Field label="Send at" for="at" hint="Leave empty to send it now.">
								<Input id="at" name="at" type="datetime-local" />
							</Field>
							<div><Button type="submit" variant="primary">Send</Button></div>
						</form>
						<form method="POST" action="?/delete" class="mt-4" use:enhance>
							<Button type="submit" variant="ghost">Delete Draft</Button>
						</form>
					</Card>
				{:else if e.status === 'scheduled' || e.status === 'sending'}
					<Card title="Stop It">
						<form method="POST" action="?/cancel" use:enhance={toasted()}>
							<p class="mb-3 text-sm text-fg-muted">Members it hasn’t gone to yet won’t get it.</p>
							<Button type="submit">Cancel Email</Button>
						</form>
					</Card>
				{:else if e.status === 'cancelled'}
					<Card title="Cancelled">
						<form method="POST" action="?/delete" use:enhance>
							<Button type="submit" variant="ghost">Delete Email</Button>
						</form>
					</Card>
				{/if}
			{/if}
		</div>
	</div>
</div>

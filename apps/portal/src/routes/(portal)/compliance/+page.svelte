<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field, Input } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head><title>Compliance</title></svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-4">
	<h1 class="text-2xl font-semibold text-fg">Compliance</h1>
	{#if data.risks.some((r) => r.status === 'requested')}
		<Card
			title="Risks for you to decide"
			description="Your IT provider recommends fixing these. If you choose not to for now, accepting records that it's your decision."
		>
			<ul class="flex flex-col divide-y divide-border" aria-label="Risks to decide">
				{#each data.risks.filter((r) => r.status === 'requested') as r (r.id)}
					<li class="flex flex-col gap-2 py-3">
						<div class="flex flex-wrap items-center gap-2">
							<span class="flex-1 font-medium text-fg">{r.title}</span>
							{#if r.band}<Badge
									tone={r.tone === 'danger'
										? 'danger'
										: r.tone === 'warning'
											? 'warning'
											: 'neutral'}
								>
									{r.band}
								</Badge>{/if}
						</div>
						<p class="text-sm text-fg">{r.statement}</p>
						<p class="text-xs text-fg-subtle">
							Accepting holds until {new Date(`${r.expiresOn}T00:00:00`).toLocaleDateString()}, when
							it's reviewed again.
						</p>
						<form method="POST" action="?/decideRisk" class="flex flex-col gap-2" use:enhance>
							<input type="hidden" name="acceptanceId" value={r.id} />
							<Field label="Your full name" for="risk-name-{r.id}">
								<Input id="risk-name-{r.id}" name="name" maxlength={200} autocomplete="name" />
							</Field>
							<Field label="Anything to add" for="risk-reason-{r.id}">
								<Input id="risk-reason-{r.id}" name="reason" maxlength={2000} />
							</Field>
							{#if form?.decided === r.id && form.message}
								<p class="text-sm text-fg" role="status">{form.message}</p>
							{/if}
							<div class="flex gap-2">
								<Button type="submit" name="decision" value="accept" variant="primary">
									Accept the Risk
								</Button>
								<Button type="submit" name="decision" value="decline">Decline</Button>
							</div>
						</form>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
	{#if data.risks.some((r) => r.status === 'accepted')}
		<Card title="Risks you've accepted">
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Accepted risks">
				{#each data.risks.filter((r) => r.status === 'accepted') as r (r.id)}
					<li class="py-2">
						<span class="font-medium text-fg">{r.title}</span>
						<span class="text-fg-muted">
							· by {r.signerName} · until {new Date(`${r.expiresOn}T00:00:00`).toLocaleDateString()}
						</span>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
	{#if data.requests.length > 0}
		<Card
			title="Evidence you're asked for"
			description="Your IT provider needs these to show your compliance."
		>
			<ul class="flex flex-col divide-y divide-border" aria-label="Evidence requests">
				{#each data.requests as r (r.id)}
					<li class="flex flex-col gap-2 py-3">
						<div class="flex flex-wrap items-center gap-2">
							<span class="flex-1 font-medium text-fg">{r.title}</span>
							{#if r.dueOn}<Badge tone="warning">
									Due {new Date(`${r.dueOn}T00:00:00`).toLocaleDateString()}
								</Badge>{/if}
							{#if r.status === 'submitted'}<Badge tone="info">Sent, waiting for review</Badge>{/if}
						</div>
						<p class="text-xs text-fg-subtle">{r.programName} · {r.controlName}</p>
						{#if r.instructions}<p class="text-sm text-fg-muted">{r.instructions}</p>{/if}
						{#if r.reviewNote}<p class="text-sm text-fg">
								Your IT provider says: {r.reviewNote}
							</p>{/if}
						<form
							method="POST"
							action="?/answer"
							enctype="multipart/form-data"
							class="flex flex-col gap-2"
							use:enhance
						>
							<input type="hidden" name="requestId" value={r.id} />
							<Field label="File" for="file-{r.id}">
								<input id="file-{r.id}" name="file" type="file" class="text-sm text-fg" />
							</Field>
							<Field label="Note" for="response-{r.id}">
								<textarea
									id="response-{r.id}"
									name="response"
									rows="2"
									maxlength={10000}
									class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
								></textarea>
							</Field>
							{#if form?.answered === r.id && form.message}
								<p class="text-sm text-fg" role="status">{form.message}</p>
							{/if}
							<div>
								<Button type="submit" variant="primary">
									{r.status === 'submitted' ? 'Send Again' : 'Send'}
								</Button>
							</div>
						</form>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
	{#if data.programs.length === 0}
		<EmptyState
			title="No compliance programs"
			description="Compliance programs your IT provider runs for you show here."
		/>
	{/if}
	{#each data.programs as p (p.id)}
		<Card title={p.name} description={p.description ?? undefined}>
			<div class="flex flex-wrap gap-6">
				{#each p.frameworks as f (f.name + f.version)}
					<div class="text-sm">
						<p class="text-fg-muted">{f.name} {f.version}</p>
						<p class="text-2xl font-bold text-fg">{f.score}%</p>
						<p class="text-xs text-fg-subtle">{f.met} of {f.applicable} requirements met</p>
					</div>
				{/each}
			</div>
			<div class="mt-3 flex flex-wrap items-center gap-2 text-sm">
				{#if p.signoff.requestedAt && !(p.signoff.last?.current ?? false)}
					<Badge tone="warning">Your sign-off is needed</Badge>
				{:else if p.signoff.last?.current}
					<Badge tone="success">Signed off by {p.signoff.last.signerName}</Badge>
				{/if}
				<a
					href={resolve('/(portal)/compliance/[id]', { id: p.id })}
					class="font-medium text-accent hover:underline"
				>
					Who Does What
				</a>
			</div>
		</Card>
	{/each}
</div>

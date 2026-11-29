<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, EmptyState, Field } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head><title>Compliance</title></svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-4">
	<h1 class="text-2xl font-semibold text-fg">Compliance</h1>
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
									{r.status === 'submitted' ? 'Send again' : 'Send'}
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
					Who does what
				</a>
			</div>
		</Card>
	{/each}
</div>

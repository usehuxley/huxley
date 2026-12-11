<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let p = $derived(data.program);
	const WHO: Record<string, string> = {
		msp: 'Your IT provider',
		client: 'You',
		shared: 'Shared',
		third_party: 'A third party'
	};
	const STATUS: Record<string, string> = {
		not_started: 'Not started',
		planned: 'Planned',
		partial: 'Partly in place',
		implemented: 'In place'
	};
	let signedNow = $derived(p.signoff.last?.current ?? false);
	let yours = $derived(
		p.matrix.filter((r) => r.responsibility === 'client' || r.responsibility === 'shared')
	);
</script>

<svelte:head><title>{p.name}</title></svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-4">
	<div>
		<a href={resolve('/(portal)/compliance')} class="text-sm text-fg-muted hover:text-fg">
			Compliance
		</a>
		<h1 class="text-2xl font-semibold text-fg">{p.name}</h1>
		{#if p.description}<p class="mt-1 text-sm text-fg-muted">{p.description}</p>{/if}
	</div>

	<Card
		title="Who does what"
		description="The controls behind this program, and whose responsibility each one is. {yours.length} of {p
			.matrix.length} are yours or shared."
	>
		<div class="overflow-x-auto">
			<table class="w-full text-left text-sm" aria-label="Who does what">
				<thead class="text-xs text-fg-muted">
					<tr>
						<th class="py-2 pr-3 font-medium">Control</th>
						<th class="py-2 pr-3 font-medium">Responsible</th>
						<th class="py-2 font-medium">Status</th>
					</tr>
				</thead>
				<tbody class="divide-y divide-border">
					{#each p.matrix as r (r.controlId)}
						<tr>
							<td class="py-2 pr-3">
								<span class="font-medium text-fg">{r.name}</span>
								{#if r.description}<p class="text-xs text-fg-muted">{r.description}</p>{/if}
							</td>
							<td class="py-2 pr-3">
								<Badge tone={r.responsibility === 'msp' ? 'neutral' : 'accent'}>
									{WHO[r.responsibility] ?? r.responsibility}{r.thirdParty
										? `: ${r.thirdParty}`
										: ''}
								</Badge>
							</td>
							<td class="py-2 text-fg-muted">{STATUS[r.status] ?? r.status}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	</Card>

	{#if form?.signed || signedNow}
		<Card title="Signed off">
			<p class="text-sm text-fg">
				{#if p.signoff.last}
					Signed off by {p.signoff.last.signerName} on
					{new Date(p.signoff.last.signedAt).toLocaleDateString()}.
				{:else}
					Thank you, it's signed off.
				{/if}
			</p>
		</Card>
	{:else if p.matrix.length > 0}
		<Card
			title="Sign off"
			description={p.signoff.last
				? 'Responsibilities have changed since the last sign-off. Read them again, then sign.'
				: 'Agree that this is how responsibility for these controls is shared.'}
		>
			<form method="POST" class="flex flex-col gap-3" use:enhance>
				<input type="hidden" name="digest" value={p.signoff.digest} />
				<Field label="Your full name" for="signoff-name">
					<Input id="signoff-name" name="name" required maxlength={200} autocomplete="name" />
				</Field>
				<label class="flex items-start gap-2 text-sm text-fg">
					<input type="checkbox" name="agree" required class="mt-1" />
					I agree this is how responsibility for these controls is shared between us and our IT provider.
				</label>
				{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
				<div><Button type="submit" variant="primary">Sign Off</Button></div>
			</form>
		</Card>
	{/if}
</div>

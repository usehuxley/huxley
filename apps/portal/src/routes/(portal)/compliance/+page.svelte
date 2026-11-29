<script lang="ts">
	import { resolve } from '$app/paths';
	import { Badge, Card, EmptyState } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

<svelte:head><title>Compliance</title></svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-4">
	<h1 class="text-2xl font-semibold text-fg">Compliance</h1>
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

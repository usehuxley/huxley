<script lang="ts">
	import { FilePenLine } from '@lucide/svelte';
	import { Badge, Button, Card, EmptyState } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let waiting = $derived(data.documents.filter((d) => !d.completed && d.status !== 'signed'));
	let done = $derived(data.documents.filter((d) => d.completed || d.status === 'signed'));
	const date = (s: string | null | undefined) => (s ? new Date(s).toLocaleDateString() : '');
</script>

<svelte:head>
	<title>Documents to Sign · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<div>
		<h1 class="text-2xl font-semibold text-fg">Documents to Sign</h1>
		<p class="mt-1 text-fg-muted">What we’ve sent you to sign, and what you’ve signed.</p>
	</div>
	<Card>
		{#if data.documents.length === 0}
			<EmptyState
				title="Nothing to Sign"
				description="Documents we send you for signature show up here."
			>
				{#snippet icon()}<FilePenLine size={24} />{/snippet}
			</EmptyState>
		{:else}
			<ul class="flex flex-col divide-y divide-border" aria-label="Documents">
				{#each [...waiting, ...done] as d (d.recipientId)}
					<li class="flex flex-wrap items-center justify-between gap-3 py-3 first:pt-0">
						<div class="min-w-0">
							<p class="font-medium text-fg">{d.title}</p>
							<p class="text-xs text-fg-muted">
								From {d.sender ?? d.orgName}{#if d.sentAt}
									· Sent {date(d.sentAt)}{/if}{#if d.expiresAt && !d.completed}
									· Sign by {date(d.expiresAt)}{/if}
							</p>
						</div>
						<div class="flex items-center gap-3">
							{#if d.completed}
								<Badge tone="success">Signed by Everyone</Badge>
							{:else if d.status === 'signed'}
								<Badge>Signed</Badge>
							{:else}
								<Badge tone="warning">Waiting for You</Badge>
							{/if}
							<form method="POST" action="?/open">
								<input type="hidden" name="recipient" value={d.recipientId} />
								<Button type="submit" size="sm" variant={d.completed ? 'secondary' : 'primary'}>
									{d.completed ? 'View' : d.status === 'signed' ? 'Open' : 'Review and Sign'}
								</Button>
							</form>
						</div>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

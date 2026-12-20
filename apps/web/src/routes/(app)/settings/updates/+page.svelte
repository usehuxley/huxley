<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Badge, Button, Card, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let u = $derived(data.updates);
	let notes = $derived(data.updates?.releaseUrl);
	let checking = $state(false);
	const checked: SubmitFunction = () => {
		checking = true;
		return async ({ result, update }) => {
			checking = false;
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (back as { message?: string } | undefined)?.message;
			toast.push({
				title: message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
	};
	const released = (name: string | null | undefined, at: string | null | undefined) =>
		[name, at ? new Date(at).toLocaleDateString() : null].filter(Boolean).join(', ');
</script>

<PageTitle title="Updates · Settings" />

{#if u}
	<Card
		title="Updates"
		description="Huxley checks daily for a new release and tells owners once about each one."
	>
		<dl class="grid max-w-2xl gap-x-6 gap-y-3 text-sm sm:grid-cols-[max-content_1fr]">
			<dt class="text-fg-muted">Running</dt>
			<dd class="font-medium text-fg" data-testid="current-version">{u.current}</dd>
			<dt class="text-fg-muted">Latest release</dt>
			<dd class="flex flex-wrap items-center gap-2">
				{#if u.latest}
					<span class="font-medium text-fg">{u.latest}</span>
					{#if u.newer}
						<Badge tone="info">Update available</Badge>
					{:else}
						<Badge tone="success">Up to date</Badge>
					{/if}
					{#if released(u.releaseName, u.publishedAt)}
						<span class="text-fg-muted">{released(u.releaseName, u.publishedAt)}</span>
					{/if}
					{#if notes}
						<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- an outside address -->
						<a class="text-accent hover:underline" href={notes} target="_blank" rel="noreferrer">
							Release notes
						</a>
					{/if}
				{:else if u.checkedAt}
					<span class="text-fg-muted">No releases yet.</span>
				{:else}
					<span class="text-fg-muted">Not checked yet.</span>
				{/if}
			</dd>
			<dt class="text-fg-muted">Last checked</dt>
			<dd class="text-fg">{u.checkedAt ? new Date(u.checkedAt).toLocaleString() : 'Never'}</dd>
			{#if u.lastError}
				<dt class="text-fg-muted">Last error</dt>
				<dd class="text-danger">{u.lastError}</dd>
			{/if}
		</dl>
		<div class="mt-4">
			{#if u.enabled}
				<form method="POST" action="?/check" use:enhance={checked}>
					<Button type="submit" disabled={checking}>{checking ? 'Checking…' : 'Check Now'}</Button>
				</form>
			{:else}
				<p class="text-sm text-fg-muted">
					Update checks are off (<code>updates.check = false</code>).
				</p>
			{/if}
		</div>
	</Card>
{/if}

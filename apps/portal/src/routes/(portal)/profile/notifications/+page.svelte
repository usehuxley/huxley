<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Card } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head>
	<title>Notification Settings · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-2xl flex-col gap-6">
	<div>
		<a href={resolve('/(portal)/profile')} class="text-sm text-accent hover:underline">
			← Your Profile
		</a>
		<h1 class="mt-1 text-2xl font-semibold text-fg">Notification Settings</h1>
	</div>
	<Card
		title="Email"
		description="Choose what we email you. Everything still shows in the portal, under Notifications."
	>
		<form
			method="POST"
			class="flex flex-col gap-4"
			use:enhance={() =>
				async ({ update }) =>
					update({ reset: false })}
		>
			<ul class="flex flex-col divide-y divide-border" aria-label="Emails">
				{#each data.preferences as p (p.key)}
					<li class="py-3 first:pt-0 last:pb-0">
						<input type="hidden" name="kind" value={p.key} />
						<label class="flex items-start gap-3">
							<input type="checkbox" name="email" value={p.key} checked={p.email} class="mt-1" />
							<span>
								<span class="block text-sm font-medium text-fg">{p.label}</span>
								<span class="block text-sm text-fg-muted">{p.description}</span>
								{#if p.alwaysSent}
									<span class="mt-0.5 block text-xs text-fg-subtle">{p.alwaysSent}</span>
								{/if}
							</span>
						</label>
					</li>
				{/each}
			</ul>
			<div><Button type="submit">Save</Button></div>
		</form>
		{#if form && 'saved' in form}<p class="mt-3 text-sm text-success" role="status">
				Your choices are saved.
			</p>{/if}
		{#if form && 'message' in form}<p class="mt-3 text-sm text-danger" role="alert">
				{form.message}
			</p>{/if}
	</Card>
</div>

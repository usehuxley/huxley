<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Card, Input, Select } from '@usehuxley/ui';
	import { KeyRound, Plus, Trash2 } from '@lucide/svelte';
	import { done } from './submit.ts';

	type Source = {
		id: string;
		name: string;
		provider: 'github' | 'gitlab';
		token: string;
		moveOnMerge: boolean;
		lastDeliveryAt?: string | null;
		lastError?: string | null;
	};
	type Props = {
		sources: Source[];
		origin: string;
		/** A secret just made, to show once. */
		secret?: { sourceId: string; secret: string } | null;
	};
	let { sources, origin, secret }: Props = $props();

	const providers = [
		{ value: 'github', label: 'GitHub' },
		{ value: 'gitlab', label: 'GitLab' }
	];
	const when = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
	const help = {
		github:
			'In the repository or organization: Settings → Webhooks → Add webhook. Payload URL: the URL below; content type application/json; secret: the secret; events: pushes, branch creation and pull requests.',
		gitlab:
			'In the project or group: Settings → Webhooks → Add new webhook. URL: the URL below; secret token: the secret; triggers: push events and merge request events.'
	};
</script>

<Card>
	<h2 class="text-base font-semibold text-fg">Git Sources</h2>
	<p class="mt-1 mb-4 text-sm text-fg-muted">
		GitHub or GitLab webhooks. Branches, pull requests and commits that mention a story (<code
			class="font-mono text-xs"
		>
			dev-42
		</code>) are linked to it.
	</p>
	{#if sources.length}
		<ul class="flex flex-col gap-4" aria-label="Git sources">
			{#each sources as source (source.id)}
				<li class="flex flex-col gap-2 rounded-control border border-border p-3">
					<form
						method="POST"
						action="?/saveSource"
						class="flex flex-wrap items-center gap-2"
						use:enhance={done('Source saved.')}
					>
						<input type="hidden" name="id" value={source.id} />
						<input type="hidden" name="provider" value={source.provider} />
						<div class="min-w-40 flex-1">
							<Input
								name="name"
								aria-label="Name of {source.name}"
								value={source.name}
								maxlength={100}
								required
							/>
						</div>
						<span class="text-xs text-fg-muted">
							{source.provider === 'github' ? 'GitHub' : 'GitLab'}
						</span>
						<label class="flex items-center gap-1.5 text-sm text-fg">
							<input type="checkbox" name="moveOnMerge" checked={source.moveOnMerge} />
							Merging moves the story to done
						</label>
						<Button type="submit" size="sm">Save</Button>
					</form>
					<div class="flex flex-col gap-1 text-xs">
						<span class="text-fg-muted">Webhook URL</span>
						<code class="font-mono break-all text-fg">{origin}/hooks/dev/{source.token}</code>
					</div>
					{#if secret?.sourceId === source.id}
						<div
							class="rounded-control border border-accent/40 bg-accent/8 p-2 text-xs"
							role="status"
						>
							<p class="text-fg-muted">Secret (copy it now; it isn't shown again):</p>
							<code class="font-mono break-all text-fg">{secret.secret}</code>
						</div>
					{/if}
					<p class="text-xs text-fg-muted">{help[source.provider]}</p>
					<div class="flex flex-wrap items-center gap-2 text-xs">
						{#if source.lastError}
							<span class="text-danger">{source.lastError}</span>
						{:else if source.lastDeliveryAt}
							<span class="text-fg-muted">
								Last delivery {when.format(new Date(source.lastDeliveryAt))}
							</span>
						{:else}
							<span class="text-fg-muted">Nothing delivered yet.</span>
						{/if}
						<form method="POST" action="?/rotateSecret" use:enhance={done(null)} class="ml-auto">
							<input type="hidden" name="id" value={source.id} />
							<Button type="submit" size="sm" variant="ghost">
								<KeyRound size={14} /> New Secret
							</Button>
						</form>
						<form method="POST" action="?/deleteSource" use:enhance={done('Source deleted.')}>
							<input type="hidden" name="id" value={source.id} />
							<Button type="submit" size="sm" variant="ghost" aria-label="Delete {source.name}">
								<Trash2 size={14} />
							</Button>
						</form>
					</div>
				</li>
			{/each}
		</ul>
	{:else}
		<p class="text-sm text-fg-muted">No Git sources yet.</p>
	{/if}
	<form
		method="POST"
		action="?/saveSource"
		data-reset
		class="mt-4 flex flex-wrap items-center gap-2 border-t border-border pt-4"
		use:enhance={done('Source added.')}
	>
		<div class="min-w-40 flex-1">
			<Input
				name="name"
				aria-label="New source's name"
				placeholder="e.g. Acme on GitHub"
				maxlength={100}
				required
			/>
		</div>
		<div class="w-32">
			<Select
				name="provider"
				aria-label="New source's provider"
				value="github"
				options={providers}
			/>
		</div>
		<label class="flex items-center gap-1.5 text-sm text-fg">
			<input type="checkbox" name="moveOnMerge" checked /> Merging moves the story to done
		</label>
		<Button type="submit" size="sm"><Plus size={15} /> Add Source</Button>
	</form>
</Card>

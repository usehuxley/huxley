<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Link2, X } from '@lucide/svelte';
	import { tick } from 'svelte';
	import { Button, Card, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import SearchField from '#lib/search/SearchField.svelte';

	let { assets }: { assets: components['schemas']['TicketAssets'] } = $props();

	// Picking an asset in the finder links it straight away.
	let text = $state('');
	let picked = $state('');
	let linkForm: HTMLFormElement | undefined = $state();
	const exclude = $derived(assets.linked.map((a) => a.id).join(','));

	async function pick(found: { id: string }) {
		picked = found.id;
		await tick();
		linkForm?.requestSubmit();
	}

	const done: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const message =
				(result.type === 'success' || result.type === 'failure'
					? (result.data as { assets?: { message?: string } } | undefined)?.assets?.message
					: undefined) ?? 'Done.';
			toast.push({ title: message, tone: result.type === 'success' ? 'success' : 'danger' });
			if (result.type === 'success') {
				text = '';
				picked = '';
			}
		};
</script>

<Card title="Assets">
	<div class="flex flex-col gap-4 text-sm">
		{#if assets.linked.length > 0}
			<ul class="flex flex-col gap-2" aria-label="Ticket assets">
				{#each assets.linked as a (a.id)}
					<li class="flex items-start justify-between gap-2">
						<div class="min-w-0">
							<a class="text-fg hover:underline" href={resolve('/(app)/assets/[id]', { id: a.id })}>
								{a.name}
							</a>
							<p class="text-xs text-fg-subtle">
								{a.typeName}{a.serialNumber ? ` · ${a.serialNumber}` : ''}
							</p>
						</div>
						{#if assets.canLink}
							<form method="POST" action="?/unlinkAsset" use:enhance={done}>
								<input type="hidden" name="assetId" value={a.id} />
								<button
									type="submit"
									class="text-fg-subtle hover:text-fg"
									aria-label="Remove {a.name}"
								>
									<X size={14} />
								</button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-fg-muted">No assets linked.</p>
		{/if}

		{#if assets.canLink && assets.requesterAssets.length > 0}
			<div>
				<p class="mb-1 text-xs font-medium tracking-wide text-fg-subtle uppercase">
					The requester's
				</p>
				<ul class="flex flex-col gap-2" aria-label="Requester assets">
					{#each assets.requesterAssets as a (a.id)}
						<li class="flex items-center justify-between gap-2">
							<span class="min-w-0 truncate text-fg">
								{a.name} <span class="text-xs text-fg-subtle">{a.typeName}</span>
							</span>
							<form method="POST" action="?/linkAsset" use:enhance={done}>
								<input type="hidden" name="assetId" value={a.id} />
								<Button type="submit" size="sm" aria-label="Link {a.name}">
									<Link2 size={14} /> Link
								</Button>
							</form>
						</li>
					{/each}
				</ul>
			</div>
		{/if}

		{#if assets.canLink}
			<div>
				<SearchField
					id="asset-find"
					source="/assets/find"
					params={exclude ? { exclude } : {}}
					bind:text
					label="Find an asset to link"
					placeholder="Find an asset to link"
					inline
					onpick={pick}
				/>
				<form
					bind:this={linkForm}
					method="POST"
					action="?/linkAsset"
					class="hidden"
					use:enhance={done}
				>
					<input type="hidden" name="assetId" value={picked} />
				</form>
			</div>
		{/if}
	</div>
</Card>

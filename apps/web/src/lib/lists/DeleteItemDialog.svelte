<!--
	Confirms deleting an engine item (workflow, form, script or snippet)
	through the page's `delete` action (`deleteAction`, #lib/server/archive.ts).
	When the API refuses because something uses the item, it lists what, with
	links, instead of deleting.
-->
<script lang="ts">
	import { applyAction, deserialize } from '$app/forms';
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { Button, Dialog, toast } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';

	type ItemUse = components['schemas']['ItemUse'];

	interface Props {
		open?: boolean;
		/** e.g. "workflow" */
		noun: string;
		/** The item's id (sent as `itemId`) and name. */
		id: string;
		name: string;
		/** What else goes with it, e.g. "Its submissions are deleted too." */
		consequence?: string;
		/** The page that has the `delete` action (default: this one). */
		path?: string;
	}

	let { open = $bindable(false), noun, id, name, consequence, path }: Props = $props();

	let busy = $state(false);
	let message = $state('');
	let usedBy: ItemUse[] = $state([]);

	// Each opening starts afresh.
	$effect(() => {
		if (open) {
			message = '';
			usedBy = [];
		}
	});

	function hrefOf(use: ItemUse): string {
		switch (use.kind) {
			case 'form':
				return resolve('/(app)/forms/[id]/edit', { id: use.id });
			case 'snippet':
				return resolve('/(app)/snippets/[id]', { id: use.id });
			case 'report':
				return resolve('/(app)/reports/[id]', { id: use.id });
			case 'report_block':
				return resolve('/(app)/report-blocks/[id]', { id: use.id });
			case 'widget':
				return resolve('/(app)/widgets/[id]', { id: use.id });
			case 'dashboard':
				return resolve('/(app)/dashboards/[id]', { id: use.id });
			case 'page':
				return `${resolve('/(app)/widget-layouts/[place]', { place: use.key })}?org=${use.id}`;
			case 'organization':
				return resolve('/(app)/reports');
			default:
				return resolve('/(app)/workflows/[id]', { id: use.id });
		}
	}

	async function remove() {
		busy = true;
		try {
			const body = new FormData();
			body.append('itemId', id);
			const response = await fetch(`${path ?? page.url.pathname}?/delete`, {
				method: 'POST',
				body,
				headers: { 'x-sveltekit-action': 'true' }
			});
			const result = deserialize(await response.text());
			if (result.type === 'success') {
				open = false;
				toast.push({ title: `Deleted ${name}.`, tone: 'success' });
				await invalidateAll();
			} else if (result.type === 'failure') {
				const data = result.data as { message?: string; usedBy?: ItemUse[] } | undefined;
				usedBy = data?.usedBy ?? [];
				message = data?.message ?? 'Could not delete it.';
			} else {
				open = false;
				toast.push({ title: `Deleted ${name}.`, tone: 'success' });
				await applyAction(result);
			}
		} finally {
			busy = false;
		}
	}
</script>

<Dialog bind:open title="Delete {name}?">
	{#if usedBy.length}
		<div role="alert" class="flex flex-col gap-2 text-sm">
			<p class="text-danger">
				This {noun} can't be deleted while it's used. Remove it from these first, or archive them:
			</p>
			<ul class="flex flex-col gap-1.5" aria-label="Used by">
				{#each usedBy as use (use.kind + use.id)}
					<li class="rounded-control border border-border px-3 py-2">
						<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- hrefOf() resolves -->
						<a class="font-semibold text-accent hover:underline" href={hrefOf(use)}>{use.name}</a>
						<span class="text-fg-subtle"> · {use.kind} · {use.orgName}</span>
						<p class="text-[12.5px] text-fg-muted">
							{use.how.charAt(0).toUpperCase() + use.how.slice(1)}{use.draft
								? ' (in its unpublished draft)'
								: ''}
						</p>
					</li>
				{/each}
			</ul>
		</div>
	{:else if message}
		<p role="alert" class="text-sm text-danger">{message}</p>
	{:else}
		<p class="text-sm text-fg-muted">
			The {noun}, its draft and every published version are deleted. This can't be undone.
			{consequence ?? ''}
		</p>
	{/if}
	{#snippet footer()}
		<Button variant="ghost" onclick={() => (open = false)}>
			{usedBy.length || message ? 'Close' : 'Cancel'}
		</Button>
		{#if !usedBy.length && !message}
			<Button variant="danger" disabled={busy} onclick={remove}>Delete</Button>
		{/if}
	{/snippet}
</Dialog>

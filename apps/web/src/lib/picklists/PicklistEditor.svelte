<!-- A Settings card that keeps one picklist: add, rename, reorder and remove
     its choices. The page's actions come from picklistActions() (server.ts). -->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import { ArrowDown, ArrowUp } from '@lucide/svelte';
	import { Button, Card, Input, toast } from '@usehuxley/ui';

	type Entry = { id: string; name: string };
	let {
		list,
		title,
		description,
		entries,
		maxlength = 100,
		placeholder = 'A new choice'
	}: {
		list: string;
		title: string;
		description?: string;
		entries: Entry[];
		maxlength?: number;
		placeholder?: string;
	} = $props();

	let renaming: string | null = $state(null);

	const done =
		(message: string, after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: result.type === 'success' });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<Card {title} {description}>
	{#if entries.length === 0}
		<p class="text-sm text-fg-muted">Nothing on the list yet.</p>
	{:else}
		<ol class="flex flex-col divide-y divide-border" aria-label={title}>
			{#each entries as e, i (e.id)}
				<li class="flex items-center justify-between gap-3 py-1.5 first:pt-0">
					{#if renaming === e.id}
						<form
							method="POST"
							action="?/picklistRename"
							class="flex flex-1 gap-2"
							use:enhance={done('Renamed.', () => (renaming = null))}
						>
							<input type="hidden" name="list" value={list} />
							<input type="hidden" name="id" value={e.id} />
							<label for="rename-{e.id}" class="sr-only">New name for {e.name}</label>
							<Input
								id="rename-{e.id}"
								name="name"
								required
								{maxlength}
								value={e.name}
								class="flex-1"
							/>
							<Button type="submit" size="sm" variant="primary">Save</Button>
							<Button size="sm" variant="ghost" onclick={() => (renaming = null)}>Cancel</Button>
						</form>
					{:else}
						<span class="min-w-0 truncate text-sm text-fg">{e.name}</span>
						<div class="flex shrink-0 gap-1">
							<form
								method="POST"
								action="?/picklistMove"
								use:enhance={done('Moved.')}
								class="flex gap-1"
							>
								<input type="hidden" name="list" value={list} />
								{#each entries as x (x.id)}<input type="hidden" name="ids" value={x.id} />{/each}
								<input type="hidden" name="id" value={e.id} />
								<Button
									type="submit"
									name="dir"
									value="up"
									size="sm"
									variant="ghost"
									disabled={i === 0}
									aria-label="Move {e.name} up"
								>
									<ArrowUp size={14} />
								</Button>
								<Button
									type="submit"
									name="dir"
									value="down"
									size="sm"
									variant="ghost"
									disabled={i === entries.length - 1}
									aria-label="Move {e.name} down"
								>
									<ArrowDown size={14} />
								</Button>
							</form>
							<Button size="sm" onclick={() => (renaming = e.id)} aria-label="Rename {e.name}">
								Rename
							</Button>
							<form method="POST" action="?/picklistRemove" use:enhance={done('Removed.')}>
								<input type="hidden" name="list" value={list} />
								<input type="hidden" name="id" value={e.id} />
								<Button type="submit" size="sm" variant="ghost" aria-label="Remove {e.name}">
									Remove
								</Button>
							</form>
						</div>
					{/if}
				</li>
			{/each}
		</ol>
	{/if}
	<form method="POST" action="?/picklistAdd" class="mt-3 flex gap-2" use:enhance={done('Added.')}>
		<input type="hidden" name="list" value={list} />
		<label for="add-{list}" class="sr-only">Add to {title}</label>
		<Input id="add-{list}" name="name" required {maxlength} {placeholder} class="flex-1" />
		<Button type="submit">Add</Button>
	</form>
</Card>

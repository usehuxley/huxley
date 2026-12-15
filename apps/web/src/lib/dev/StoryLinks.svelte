<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button, Input, Select } from '@usehuxley/ui';
	import { X } from '@lucide/svelte';
	import { done } from './submit.ts';

	type Props = {
		links: {
			id: string;
			relation: string;
			storyId: string;
			reference: string;
			title: string;
			stateName: string;
			done: boolean;
		}[];
		canWrite: boolean;
	};
	let { links, canWrite }: Props = $props();

	const RELATIONS: Record<string, string> = {
		blocks: 'Blocks',
		blocked_by: 'Blocked by',
		relates_to: 'Relates to',
		duplicates: 'Duplicates',
		duplicated_by: 'Duplicated by'
	};
	const VERBS = [
		{ value: 'blocks', label: 'Blocks' },
		{ value: 'relates_to', label: 'Relates to' },
		{ value: 'duplicates', label: 'Duplicates' }
	];
</script>

<section class="flex flex-col gap-2" aria-label="Linked stories">
	<h2 class="text-sm font-semibold text-fg">Linked Stories</h2>
	{#if links.length}
		<ul class="flex flex-col gap-1.5">
			{#each links as link (link.id)}
				<li class="group flex items-center gap-2 text-sm">
					<span class="w-24 flex-none text-xs text-fg-muted">{RELATIONS[link.relation]}</span>
					<a
						href={resolve('/(app)/dev/stories/[id]', { id: link.storyId })}
						class="min-w-0 flex-1 truncate hover:underline {link.done
							? 'text-fg-muted line-through'
							: 'text-fg'}"
					>
						<span class="font-mono text-xs text-fg-subtle">{link.reference}</span>
						{link.title}
					</a>
					<span class="text-xs text-fg-subtle">{link.stateName}</span>
					{#if canWrite}
						<form method="POST" action="?/unlink" use:enhance={done(null)}>
							<input type="hidden" name="id" value={link.id} />
							<button
								class="grid size-6 place-items-center rounded text-fg-subtle opacity-0 group-hover:opacity-100 hover:text-danger focus:opacity-100"
								aria-label="Unlink {link.reference}"
							>
								<X size={13} />
							</button>
						</form>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}
	{#if canWrite}
		<form
			method="POST"
			action="?/link"
			data-reset
			use:enhance={done('Linked.')}
			class="flex flex-wrap gap-2"
		>
			<div class="w-32">
				<Select name="verb" aria-label="Relation" value="relates_to" options={VERBS} />
			</div>
			<div class="min-w-28 flex-1">
				<Input name="story" aria-label="Story to link" placeholder="DEV-12" required />
			</div>
			<Button type="submit" size="sm">Link</Button>
		</form>
	{/if}
</section>

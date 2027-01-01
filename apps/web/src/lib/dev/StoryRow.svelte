<script lang="ts">
	import { resolve } from '$app/paths';
	import { LABEL_TONES, TYPE_TONES, typeLabel, type StoryType } from './labels.ts';

	type Props = {
		story: {
			id: string;
			reference: string;
			storyType: string;
			title: string;
			stateName: string;
			stateCategory: string;
			ownerIds: string[];
			labelIds: string[];
			orgName: string;
			forClient: boolean;
			estimate?: number | null;
			epicName?: string | null;
			archived: boolean;
		};
		refs: {
			people: { id: string; name: string }[];
			labels: { id: string; name: string; color: string }[];
		};
	};
	let { story, refs }: Props = $props();

	let owners = $derived(
		story.ownerIds.map((id) => refs.people.find((p) => p.id === id)?.name).filter(Boolean)
	);
	let labels = $derived(refs.labels.filter((l) => story.labelIds.includes(l.id)));
</script>

<tr>
	<td>
		<div class="flex flex-wrap items-center gap-2">
			<span
				class="rounded px-1.5 py-0.5 text-[11px] font-semibold {TYPE_TONES[
					story.storyType as StoryType
				] ?? ''}"
			>
				{typeLabel(story.storyType)}
			</span>
			<a href={resolve('/(app)/dev/stories/[id]', { id: story.id })} data-row-link>
				{story.title}
			</a>
			{#each labels as label (label.id)}
				<span
					class="rounded-full px-2 py-0.5 text-[11px] font-medium {LABEL_TONES[label.color] ??
						LABEL_TONES.slate}"
				>
					{label.name}
				</span>
			{/each}
			{#if story.archived}<span class="text-xs text-fg-subtle">Archived</span>{/if}
		</div>
		<p class="mt-0.5 font-mono text-xs text-fg-subtle">
			{story.reference}{#if story.epicName}<span class="font-sans"> · {story.epicName}</span>{/if}
		</p>
	</td>
	<td class="whitespace-nowrap text-fg-muted">
		<span
			class="mr-1.5 inline-block size-2 rounded-full {story.stateCategory === 'done'
				? 'bg-success'
				: story.stateCategory === 'started'
					? 'bg-accent'
					: 'bg-border-strong'}"
			aria-hidden="true"
		></span>{story.stateName}
	</td>
	<td class="hidden text-fg-muted lg:table-cell">{owners.join(', ')}</td>
	<td class="hidden text-fg-muted md:table-cell">
		{story.forClient ? story.orgName : 'Internal'}
	</td>
	<td class="text-right text-fg-muted tabular-nums">{story.estimate ?? ''}</td>
</tr>

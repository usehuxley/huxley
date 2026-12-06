<!--
	The side panel after a + on the form designer's canvas: what kind of
	field to add there.
-->
<script lang="ts">
	import { Plus } from '@lucide/svelte';
	import type { FieldKind } from '@usehuxley/ui';
	import SidePanel from '#lib/workflows/editor/SidePanel.svelte';
	import { KIND_GROUPS } from './kinds.ts';

	let {
		where,
		onpick,
		oncancel
	}: {
		/** Where it goes, e.g. "Add a field after Name". */
		where: string;
		onpick: (kind: FieldKind) => void;
		oncancel: () => void;
	} = $props();
</script>

<SidePanel
	icon={Plus}
	kicker="Add a field"
	title="What kind of answer?"
	description={where}
	label="Field types"
	onclose={oncancel}
>
	{#each KIND_GROUPS as group (group.label)}
		<section class="flex flex-col gap-1.5">
			<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">
				{group.label}
			</h3>
			<ul class="flex flex-col gap-1">
				{#each group.kinds as info (info.kind)}
					<li>
						<button
							type="button"
							class="flex w-full items-center gap-3 rounded-control border border-border bg-surface px-2.5 py-2 text-left hover:border-accent hover:bg-accent-soft/30"
							onclick={() => onpick(info.kind)}
						>
							<span
								class="grid size-8 shrink-0 place-items-center rounded-control bg-accent-soft text-accent"
							>
								<info.icon size={16} />
							</span>
							<span class="min-w-0">
								<span class="block text-sm font-semibold text-fg">{info.label}</span>
								<span class="block text-xs text-fg-muted">{info.blurb}</span>
							</span>
						</button>
					</li>
				{/each}
			</ul>
		</section>
	{/each}
</SidePanel>

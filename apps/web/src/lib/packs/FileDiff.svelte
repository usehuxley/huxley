<!-- One file as installed and as the pack has it, line by line. -->
<script lang="ts">
	import { collapsed, lineDiff } from './lineDiff.ts';

	let { installed, pack, path }: { installed: string; pack: string; path: string } = $props();
	let rows = $derived(collapsed(lineDiff(installed, pack)));
	let added = $derived(rows.filter((r) => r.kind === 'add').length);
	let removed = $derived(rows.filter((r) => r.kind === 'del').length);
</script>

<div class="flex flex-col gap-2">
	<p class="text-xs text-fg-muted">
		<code class="font-mono">{path}</code>
		{#if !installed}· new in this version{:else if !pack}· not in this version{/if}
		· <span class="text-success">+{added}</span> <span class="text-danger">−{removed}</span>
	</p>
	<div
		class="max-h-[60vh] overflow-auto rounded-control border border-border bg-surface font-mono text-xs leading-relaxed"
		role="table"
		aria-label="Changes to {path}"
	>
		{#each rows as row, i (i)}
			{#if row.kind === 'skip'}
				<div class="bg-surface-sunken px-3 py-0.5 text-fg-subtle" role="row">
					<span role="cell">… {row.count} unchanged line{row.count === 1 ? '' : 's'}</span>
				</div>
			{:else}
				<div
					class="flex whitespace-pre-wrap {row.kind === 'add'
						? 'bg-success/10 text-fg'
						: row.kind === 'del'
							? 'bg-danger/10 text-fg'
							: 'text-fg-muted'}"
					role="row"
				>
					<span
						class="w-6 shrink-0 text-center select-none"
						role="cell"
						aria-label={row.kind === 'add' ? 'Added' : row.kind === 'del' ? 'Removed' : 'Unchanged'}
					>
						{row.kind === 'add' ? '+' : row.kind === 'del' ? '−' : ''}
					</span>
					<span class="min-w-0 flex-1 pr-3" role="cell">{row.text}</span>
				</div>
			{/if}
		{/each}
	</div>
</div>

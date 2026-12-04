<script lang="ts">
	import Chip from './Chip.svelte';
	import VersionTag from './VersionTag.svelte';

	/** The published version, and a chip for a draft that isn't published. */
	let {
		currentVersion,
		draftChanged
	}: { currentVersion: number | null | undefined; draftChanged: boolean } = $props();
</script>

<div class="flex items-center gap-1.5">
	{#if currentVersion}
		<VersionTag version={currentVersion} />
		{#if draftChanged}
			<Chip tone="warning" title="Unpublished changes saved as a draft">
				Draft v{currentVersion + 1}
			</Chip>
		{/if}
	{:else}
		<Chip tone="warning" title="Never published">Draft v1</Chip>
	{/if}
</div>

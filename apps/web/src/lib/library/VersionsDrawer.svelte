<!--
	A library item's published versions, newest first: each opens read-only
	in the editor (`hrefOf`), with its release notes and the pack it came from.
-->
<script lang="ts">
	import { Badge, Button, Drawer } from '@usehuxley/ui';
	import { fromPack } from '#lib/packs/origin.ts';
	import type { PackOrigin } from '#lib/packs/origin.ts';

	type Version = {
		version: number;
		createdAt: string;
		notes?: string | null;
		pack?: PackOrigin | null;
	};
	let {
		open = $bindable(false),
		name,
		versions,
		currentVersion,
		hrefOf
	}: {
		open?: boolean;
		name: string;
		versions: Version[];
		currentVersion: number | null | undefined;
		hrefOf: (version: number) => string;
	} = $props();

	const when = (v: string) => new Date(v).toLocaleString();
</script>

<Drawer bind:open title="Versions" description="{name} · {versions.length} published">
	{#if versions.length === 0}
		<p class="text-sm text-fg-muted">Not published yet.</p>
	{/if}
	<ul class="flex flex-col gap-3 text-sm" aria-label="Versions">
		{#each versions as v (v.version)}
			<li>
				<!-- hrefOf resolves it. -->
				<!-- eslint-disable svelte/no-navigation-without-resolve -->
				<a
					href={hrefOf(v.version)}
					class="font-medium text-accent hover:underline"
					onclick={() => (open = false)}
				>
					Version {v.version}
				</a>
				<!-- eslint-enable svelte/no-navigation-without-resolve -->
				{#if v.version === currentVersion}<Badge tone="success">Live</Badge>{/if}
				<span class="text-fg-muted">· {when(v.createdAt)}</span>
				{#if v.pack}<p class="text-xs text-fg-muted">{fromPack(v.pack)}</p>{/if}
				{#if v.notes}<p class="text-fg-muted">{v.notes}</p>{/if}
			</li>
		{/each}
	</ul>
	{#snippet footer()}
		<Button variant="primary" onclick={() => (open = false)}>Done</Button>
	{/snippet}
</Drawer>

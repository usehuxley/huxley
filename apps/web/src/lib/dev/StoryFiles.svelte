<script lang="ts">
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Button } from '@usehuxley/ui';
	import { Paperclip, X } from '@lucide/svelte';
	import ScanBadge from '#lib/files/ScanBadge.svelte';
	import { done } from './submit.ts';

	type Props = {
		attachments: { id: string; filename: string; sizeBytes: number; scanStatus: string }[];
		canWrite: boolean;
	};
	let { attachments, canWrite }: Props = $props();

	const size = (n: number) =>
		n < 1024
			? `${n} B`
			: n < 1048576
				? `${(n / 1024).toFixed(0)} KB`
				: `${(n / 1048576).toFixed(1)} MB`;
</script>

<section class="flex flex-col gap-2" aria-label="Files">
	<h2 class="text-sm font-semibold text-fg">Files</h2>
	{#if attachments.length}
		<ul class="flex flex-col gap-1.5">
			{#each attachments as file (file.id)}
				<li class="group flex items-center gap-2 text-sm">
					<Paperclip size={13} class="flex-none text-fg-subtle" />
					{#if file.scanStatus === 'infected'}
						<span class="min-w-0 flex-1 truncate text-fg-muted">{file.filename}</span>
					{:else}
						<a
							href={resolve('/(app)/attachments/[id]', { id: file.id })}
							class="min-w-0 flex-1 truncate text-fg hover:underline"
						>
							{file.filename}
						</a>
					{/if}
					<ScanBadge status={file.scanStatus} />
					<span class="text-xs text-fg-subtle">{size(file.sizeBytes)}</span>
					{#if canWrite}
						<form method="POST" action="?/deleteAttachment" use:enhance={done('File deleted.')}>
							<input type="hidden" name="id" value={file.id} />
							<button
								class="grid size-6 place-items-center rounded text-fg-subtle opacity-0 group-hover:opacity-100 hover:text-danger focus:opacity-100"
								aria-label="Delete {file.filename}"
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
			action="?/upload"
			enctype="multipart/form-data"
			data-reset
			use:enhance={done('File uploaded.')}
			class="flex flex-wrap items-center gap-2"
		>
			<label class="sr-only" for="story-file">File</label>
			<input
				id="story-file"
				name="file"
				type="file"
				required
				class="min-w-0 flex-1 text-sm text-fg"
			/>
			<Button type="submit" size="sm">Upload</Button>
		</form>
	{/if}
</section>

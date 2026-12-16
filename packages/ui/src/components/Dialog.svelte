<script lang="ts">
	import type { Snippet } from 'svelte';
	import { Dialog } from 'bits-ui';
	import { X } from '@lucide/svelte';

	type Props = {
		open?: boolean;
		title: string;
		description?: string;
		/** Footer content, usually action buttons. */
		footer?: Snippet;
		children?: Snippet;
		/** `wide` for a roomy form; `md` (the default) for forms; `editor`
		 * is the one fixed large size (near the whole screen) whose body a
		 * single editor fills — see `CodeEditorDialog`. */
		size?: 'md' | 'wide' | 'editor';
	};

	let {
		open = $bindable(false),
		title,
		description,
		footer,
		children,
		size = 'md'
	}: Props = $props();

	// The editor size doesn't follow its content: whatever it's opened
	// from, it's the same size (shrinking with the screen).
	const sizes = {
		md: 'max-w-lg',
		wide: 'max-w-5xl',
		editor: 'h-[min(85dvh,60rem)] max-w-[75rem]'
	} as const;
</script>

<Dialog.Root bind:open>
	<Dialog.Portal>
		<Dialog.Overlay class="fixed inset-0 z-40 bg-overlay" />
		<Dialog.Content
			class="fixed top-1/2 left-1/2 z-50 flex max-h-[calc(100dvh-2rem)] w-[calc(100%-2rem)] {sizes[
				size
			]} -translate-x-1/2 -translate-y-1/2 flex-col rounded-card border border-border bg-surface-raised shadow-overlay"
		>
			<div class="flex shrink-0 items-start justify-between gap-4 px-5 pt-5">
				<div>
					<Dialog.Title class="text-base font-semibold text-fg">{title}</Dialog.Title>
					{#if description}
						<Dialog.Description class="mt-1 text-sm text-fg-muted">
							{description}
						</Dialog.Description>
					{/if}
				</div>
				<Dialog.Close
					class="rounded-control p-1 text-fg-muted hover:bg-surface-sunken"
					aria-label="Close"
				>
					<X size={18} />
				</Dialog.Close>
			</div>
			<!-- A tall body scrolls; the title and buttons stay in view. -->
			{#if children}
				<div
					class="min-h-0 flex-1 px-5 py-4 {size === 'editor' ? 'flex flex-col' : 'overflow-y-auto'}"
				>
					{@render children()}
				</div>
			{/if}
			{#if footer}
				<div class="flex shrink-0 justify-end gap-2 border-t border-border px-5 py-3">
					{@render footer()}
				</div>
			{/if}
		</Dialog.Content>
	</Dialog.Portal>
</Dialog.Root>

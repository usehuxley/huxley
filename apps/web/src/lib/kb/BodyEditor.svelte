<!--
	An article's markdown text, with Write and Preview tabs. The preview is
	rendered by the server as readers see it (/knowledge/preview).
-->
<script lang="ts">
	import { ArticleBody, CodeEditor } from '@usehuxley/ui';

	let {
		value = $bindable(''),
		id = 'kb-body',
		name = 'body',
		label = 'Text',
		error
	}: { value?: string; id?: string; name?: string; label?: string; error?: string } = $props();

	let tab: 'write' | 'preview' = $state('write');
	let preview = $state('');
	let previewing = $state(false);

	async function showPreview() {
		tab = 'preview';
		previewing = true;
		try {
			const res = await fetch('/knowledge/preview', {
				method: 'POST',
				headers: { 'content-type': 'application/json' },
				body: JSON.stringify({ body: value })
			});
			preview = res.ok ? ((await res.json()) as { html: string }).html : '';
		} finally {
			previewing = false;
		}
	}
</script>

<div class="flex flex-col gap-2">
	<div class="flex items-center justify-between">
		<span class="text-sm font-medium text-fg" id="{id}-label">{label}</span>
		<div class="flex gap-1" role="tablist" aria-label={label}>
			<button
				type="button"
				role="tab"
				aria-selected={tab === 'write'}
				class="rounded-control px-2 py-1 text-sm {tab === 'write'
					? 'bg-surface-sunken text-fg'
					: 'text-fg-muted'}"
				onclick={() => (tab = 'write')}
			>
				Write
			</button>
			<button
				type="button"
				role="tab"
				aria-selected={tab === 'preview'}
				class="rounded-control px-2 py-1 text-sm {tab === 'preview'
					? 'bg-surface-sunken text-fg'
					: 'text-fg-muted'}"
				onclick={showPreview}
			>
				Preview
			</button>
		</div>
	</div>
	<div hidden={tab !== 'write'}>
		<CodeEditor
			{id}
			{name}
			{label}
			language="markdown"
			lines={20}
			bind:value
			placeholder="Markdown: # headings, **bold**, `code`, lists, tables and [links](https://…)"
		/>
	</div>
	{#if tab === 'preview'}
		<div
			class="min-h-40 rounded-control border border-border bg-surface px-4 py-3"
			aria-busy={previewing}
		>
			{#if value.trim() === ''}
				<p class="text-sm text-fg-muted">Nothing to preview yet.</p>
			{:else}
				<ArticleBody html={preview} label="Preview" />
			{/if}
		</div>
	{/if}
	{#if error}<p class="text-sm text-danger">{error}</p>{/if}
</div>

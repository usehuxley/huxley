<!--
	What an assistant's tool call asks for. A form call shows the form as it
	would be filled in (disabled: it's only a preview), with its JSON a
	toggle away; other calls, and forms that can't be drawn, show the JSON.
-->
<script lang="ts">
	import { Button, FormRenderer } from '@usehuxley/ui';
	import { formPreviewOf } from './form-preview.ts';

	let {
		call,
		idPrefix
	}: {
		call: { id: string; name: string; input: unknown };
		/** Unique on the page: a call can show both in the history and waiting. */
		idPrefix: string;
	} = $props();

	let preview = $derived(formPreviewOf(call.name, call.input));
	let form = $derived(preview === 'invalid' ? null : preview);
	let showJson = $state(false);
</script>

{#if form && !showJson}
	<div
		class="flex flex-col gap-3 rounded-control border border-border bg-surface p-3"
		role="group"
		aria-label="Form preview"
		data-testid="form-preview"
	>
		{#if form.name || form.description}
			<div>
				{#if form.name}<p class="text-sm font-semibold text-fg">{form.name}</p>{/if}
				{#if form.description}<p class="text-xs text-fg-muted">{form.description}</p>{/if}
			</div>
		{/if}
		<!-- Disabled: nothing in the preview is answered or sent with the decision. -->
		<fieldset disabled class="min-w-0">
			<FormRenderer schema={form.schema} ui={form.ui} idPrefix="{idPrefix}-{call.id}" />
		</fieldset>
		{#if form.keepsUi}
			<p class="text-xs text-fg-muted">The form's hints (order, help, widgets) stay as they are.</p>
		{/if}
	</div>
{:else}
	{#if preview === 'invalid'}
		<p class="text-xs text-fg-muted">
			This form can't be previewed, so here is what was asked for.
		</p>
	{/if}
	<pre
		class="max-h-48 overflow-auto rounded-control bg-surface-sunken p-2 font-mono text-xs">{JSON.stringify(
			call.input,
			null,
			2
		)}</pre>
{/if}
{#if form}
	<div>
		<Button
			type="button"
			variant="ghost"
			size="sm"
			aria-pressed={showJson}
			onclick={() => (showJson = !showJson)}
		>
			{showJson ? 'Show Preview' : 'Show JSON'}
		</Button>
	</div>
{/if}

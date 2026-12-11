<!--
	A library item's draft and its published version (ADR-122): what's
	published, Save draft (submits the page's draft form) and Publish, which
	asks for release notes and publishes the saved draft (`?/publish`).
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Check, TriangleAlert } from '@lucide/svelte';
	import { Badge, Button, Dialog, Field, Input } from '@usehuxley/ui';

	let {
		currentVersion,
		draftChanged,
		unsaved,
		canEdit,
		draftForm,
		what,
		blocked,
		badges = true,
		ondiscard
	}: {
		/** The published version (none: never published). */
		currentVersion: number | null | undefined;
		/** The saved draft differs from the published version. */
		draftChanged: boolean;
		/** There are edits the draft doesn't have yet. */
		unsaved: boolean;
		canEdit: boolean;
		/** The id of the form that saves the draft. */
		draftForm: string;
		/** What publishing changes, e.g. "Workflows read it from then on." */
		what: string;
		/** Why the draft can't be saved as it is, if it can't. */
		blocked?: string;
		/** Shows what's published here (off when the page shows it by the title). */
		badges?: boolean;
		/** Throws the unsaved edits away (back to the saved draft). */
		ondiscard?: () => void;
	} = $props();

	let open = $state(false);
	let next = $derived((currentVersion ?? 0) + 1);
	let publishable = $derived(draftChanged || unsaved);
</script>

<div class="flex flex-wrap items-center gap-2">
	{#if badges}
		{#if currentVersion}
			<Badge tone="success">Version {currentVersion} published</Badge>
		{:else}
			<Badge tone="warning">Not published</Badge>
		{/if}
		{#if currentVersion && draftChanged && !unsaved}
			<Badge tone="warning">Draft not published</Badge>
		{/if}
	{/if}
	{#if canEdit}
		{#if badges}<span class="mx-0.5 h-[22px] w-px bg-border" aria-hidden="true"></span>{/if}
		{#if unsaved}
			<span class="inline-flex items-center gap-1.5 text-[12.5px] font-semibold text-warning">
				<span class="size-1.5 rounded-full bg-warning"></span> Unsaved changes
			</span>
			{#if ondiscard}
				<Button size="sm" variant="ghost" onclick={ondiscard}>Discard</Button>
			{/if}
		{/if}
		<Button
			type="submit"
			form={draftForm}
			size="sm"
			variant={unsaved ? 'primary' : 'secondary'}
			disabled={!unsaved || !!blocked}
			title={unsaved ? blocked : undefined}
		>
			{#if unsaved}Save Draft{:else}<Check size={15} /> Saved{/if}
		</Button>
		<Button
			size="sm"
			variant="primary"
			disabled={!publishable}
			title={publishable ? undefined : 'The draft is the published version'}
			onclick={() => (open = true)}
		>
			Publish v{next}
		</Button>
	{/if}
</div>

<Dialog bind:open title="Publish version {next}" description={what}>
	<form
		method="POST"
		action="?/publish"
		id="publish-form"
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				await update({ reset: false });
				if (result.type === 'success') open = false;
			}}
	>
		{#if unsaved}
			<p
				class="flex items-center gap-2 rounded-card bg-warning/10 px-3 py-2.5 text-sm font-medium text-fg"
			>
				<TriangleAlert size={16} class="shrink-0 text-warning" />
				Save the draft first: publishing uses the saved draft.
			</p>
		{/if}
		<Field label="Release notes" for="release-notes" hint="Optional">
			<Input id="release-notes" name="notes" maxlength={2000} />
		</Field>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (open = false)}>Cancel</Button>
		<Button type="submit" form="publish-form" variant="primary" disabled={unsaved}>
			Publish Version {next}
		</Button>
	{/snippet}
</Dialog>

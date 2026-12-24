<script lang="ts">
	import { enhance } from '#lib/enhance.ts';
	import { Badge, Button, Card } from '@usehuxley/ui';
	import type { components } from '@usehuxley/api-client';
	import ModelPicker from './ModelPicker.svelte';
	import { describeChoice, type AiChoice, type AiProvider, type AiUse } from './choice.ts';

	type Setting = components['schemas']['AiSetting'];
	type Test = { ok: boolean; message: string; model?: string | null };

	let {
		use,
		title,
		description,
		own,
		effective,
		providers,
		orgId,
		action = 'save',
		removable = true,
		testable = true,
		test
	}: {
		use: AiUse;
		title: string;
		description: string;
		/** This organization's own choice. */
		own: Setting | null | undefined;
		/** The choice in effect here. */
		effective: Setting | null | undefined;
		providers: AiProvider[];
		orgId: string;
		/** The form action that saves the choice. */
		action?: string;
		removable?: boolean;
		testable?: boolean;
		/** This card's last test result. */
		test?: Test | null;
	} = $props();

	// The picker starts at what's in effect, so saving it here is one click.
	let choice = $derived<AiChoice | null>(own?.choice ?? effective?.choice ?? null);
	let inherited = $derived(effective && effective.orgId !== orgId);
</script>

<div role="region" aria-label={title}>
	<Card {title}>
		<p class="mb-3 text-sm text-fg-muted">{description}</p>
		{#if effective}
			<div
				class="mb-4 flex flex-wrap items-center gap-2 text-sm"
				data-testid="{use}-{action}-effective"
			>
				<Badge tone="info">{describeChoice(effective.choice, providers, use)}</Badge>
				{#if effective.choice.connection}
					<span class="font-mono text-xs text-fg-muted">via {effective.choice.connection}</span>
				{/if}
				{#if effective.source === 'variable'}
					<span class="text-fg-muted">from the workflow default</span>
				{/if}
				{#if inherited}
					<span class="text-fg-muted">set at {effective.orgName}</span>
				{/if}
			</div>
		{:else}
			<p class="mb-4 text-sm text-fg-muted" data-testid="{use}-{action}-effective">
				Nothing chosen yet.
			</p>
		{/if}

		<form
			method="POST"
			action="?/{action}"
			use:enhance={() =>
				({ update }) =>
					update({ reset: false })}
		>
			<input type="hidden" name="orgId" value={orgId} />
			<input type="hidden" name="use" value={use} />
			<ModelPicker
				bind:value={choice}
				{providers}
				{orgId}
				{use}
				name="choice"
				id="{use}-{action}"
			/>
			<div class="mt-3 flex flex-wrap gap-2">
				<Button type="submit" disabled={!choice}>Save</Button>
				{#if testable}
					<Button type="submit" variant="secondary" formaction="?/test" disabled={!choice}>
						Test
					</Button>
				{/if}
				{#if removable && own}
					<Button type="submit" variant="danger" formaction="?/remove">Remove</Button>
				{/if}
			</div>
		</form>
		{#if test}
			<p
				class="mt-3 text-sm {test.ok ? 'text-success' : 'text-danger'}"
				role="status"
				data-testid="{use}-test"
			>
				{test.ok
					? use === 'chat'
						? `Working: ${test.model} said “${test.message}”`
						: `Working: ${test.model} gave ${test.message}`
					: test.message}
			</p>
		{/if}
	</Card>
</div>

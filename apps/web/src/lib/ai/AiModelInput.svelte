<script lang="ts">
	import { resolve } from '$app/paths';
	import { SvelteURLSearchParams } from 'svelte/reactivity';
	import ModelPicker from './ModelPicker.svelte';
	import { parseChoice, type AiChoice, type AiProvider, type AiUse } from './choice.ts';

	/** An AI model choice in a form, with the providers `orgId` can use
	 * fetched on the way in (for variables and other plain forms). */
	let {
		orgId,
		name,
		value,
		use = 'chat',
		id = 'ai-model'
	}: {
		orgId: string;
		name: string;
		/** The value as stored (a choice object), if any. */
		value?: unknown;
		use?: AiUse;
		id?: string;
	} = $props();

	let choice = $derived<AiChoice | null>(parseChoice(value));
	let providers: AiProvider[] = $state([]);
	let loaded = $state(false);
	$effect(() => {
		const query = new SvelteURLSearchParams({ orgId, use });
		void fetch(`${resolve('/(app)/ai/providers')}?${query}`)
			.then((r) => (r.ok ? r.json() : []))
			.then((list: AiProvider[]) => {
				providers = list;
				loaded = true;
			});
	});
</script>

<ModelPicker bind:value={choice} {providers} {orgId} {use} {name} {id} />
{#if loaded && providers.length === 0}
	<p class="mt-1 text-xs text-fg-muted">
		No AI providers here yet: add one in
		<a class="text-accent hover:underline" href={resolve('/(app)/integrations')}>Integrations</a>.
	</p>
{/if}

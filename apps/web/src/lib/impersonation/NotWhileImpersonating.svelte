<!--
	Shown in place of a page or panel the API closes while impersonating
	(ADR-144): secrets, even to read, and access administration.
-->
<script lang="ts">
	import { VenetianMask } from '@lucide/svelte';
	import { EmptyState } from '@usehuxley/ui';

	type Props = {
		/** In Title Case, e.g. "Git Sources Aren’t Available While Impersonating". */
		title: string;
		/** Why, in a sentence. */
		why?: string;
	};

	let {
		title,
		why = 'They show secrets, so they’re closed while you’re viewing as someone else. End the impersonation to see them.'
	}: Props = $props();
</script>

<div data-testid="not-while-impersonating">
	<EmptyState {title} description={why}>
		{#snippet icon()}<VenetianMask size={20} />{/snippet}
	</EmptyState>
</div>

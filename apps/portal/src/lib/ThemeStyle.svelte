<script lang="ts">
	import { browser } from '$app/env';

	/**
	 * The portal theme (docs/theming.md), as a style element carrying the
	 * page's style nonce: the server writes a placeholder the hooks replace,
	 * and the browser reads the nonce the page was served with. The CSS comes
	 * from the API, built from validated colours only.
	 */
	let { css }: { css: string | null | undefined } = $props();

	const nonce = browser
		? (document.querySelector<HTMLMetaElement>('meta[name="huxley-style-nonce"]')?.content ?? '')
		: '%huxley.style_nonce%';
	// Never markup: a theme's CSS has no angle brackets.
	let tag = $derived(
		css && !css.includes('<') ? `<style nonce="${nonce}" data-portal-theme>${css}</style>` : ''
	);
</script>

<svelte:head>
	<!-- eslint-disable-next-line svelte/no-at-html-tags -- generated CSS, checked above -->
	{@html tag}
</svelte:head>

<script lang="ts">
	import './layout.css';
	import { Toaster } from '@usehuxley/ui';
	import { onMount } from 'svelte';
	import type { LayoutProps } from './$types';

	let { data, children }: LayoutProps = $props();
	// Interactive from here on (end-to-end tests wait for it).
	onMount(() => document.documentElement.setAttribute('data-hydrated', ''));
</script>

<svelte:head>
	{#if data.platform.favicon}
		<!-- The MSP's own icon (Platform branding at the top organization). -->
		<link rel="icon" href="/branding/favicon?v={data.platform.favicon}" />
		<link rel="apple-touch-icon" href="/branding/favicon?v={data.platform.favicon}" />
	{:else}
		<!-- The Huxley robot, from static/ (/favicon.ico is there too, for browsers that ask). -->
		<link rel="icon" href="/favicon-32x32.png" type="image/png" sizes="32x32" />
		<link rel="icon" href="/icon-192.png" type="image/png" sizes="192x192" />
		<link rel="apple-touch-icon" href="/apple-touch-icon.png" />
	{/if}
	{#if data.platform.theme}
		<!-- The staff theme (Platform branding): its rules outrank the built-in ones. -->
		<link rel="stylesheet" href="/theme.css?v={data.platform.theme}" />
	{/if}
	<title>{data.platform.name}</title>
</svelte:head>

{@render children()}
<Toaster />

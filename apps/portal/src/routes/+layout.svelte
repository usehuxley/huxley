<script lang="ts">
	import './layout.css';
	import { Toaster } from '@usehuxley/ui';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();
</script>

<svelte:head>
	<link rel="icon" href="/favicon-32x32.png" type="image/png" sizes="32x32" />
	<link rel="icon" href="/icon-192.png" type="image/png" sizes="192x192" />
	<link rel="apple-touch-icon" href="/apple-touch-icon.png" />
	<title>Support portal</title>
</svelte:head>

{@render children()}
<Toaster />

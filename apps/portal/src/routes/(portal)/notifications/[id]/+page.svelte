<script lang="ts">
	import { resolve } from '$app/paths';
	import { ArticleBody, Badge, Button, Card } from '@usehuxley/ui';
	import { severityLabel, severityTone } from '#lib/notifications/severity.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let n = $derived(data.notice);
	const timeFormat = new Intl.DateTimeFormat(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	});
</script>

<svelte:head>
	<title>{n.title} · {data.me.branding?.name ?? 'Support portal'}</title>
</svelte:head>

<div class="mx-auto flex max-w-3xl flex-col gap-6">
	<div>
		<a href={resolve('/(portal)/notifications')} class="text-sm text-fg-muted hover:underline">
			Notifications
		</a>
		<h1 class="mt-1 flex flex-wrap items-center gap-2 text-2xl font-semibold text-fg">
			{n.title}
			{#if n.severity !== 'info'}
				<Badge tone={severityTone(n.severity)}>{severityLabel(n.severity)}</Badge>
			{/if}
		</h1>
		<p class="mt-1 text-sm text-fg-muted">{timeFormat.format(new Date(n.createdAt))}</p>
	</div>
	<Card>
		{#if n.body.trim()}
			<ArticleBody html={n.bodyHtml} label="Message" />
		{/if}
		{#if n.link}
			<p class={n.body.trim() ? 'mt-4' : ''}>
				<Button href={n.link} size="sm" rel="noopener noreferrer">Open Link</Button>
			</p>
		{/if}
	</Card>
</div>

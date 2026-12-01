<script lang="ts">
	import { resolve } from '$app/paths';
	import { Card } from '@usehuxley/ui';
	import TemplateForm from '#lib/kb/TemplateForm.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<svelte:head>
	<title>New template · Knowledge · Huxley</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<header>
		<p class="text-sm">
			<a class="text-fg-muted hover:text-fg" href={resolve('/(app)/knowledge')}>Knowledge</a>
			<span class="text-fg-subtle">/</span>
			<a class="text-fg-muted hover:text-fg" href={resolve('/(app)/knowledge/templates')}>
				Templates
			</a>
		</p>
		<h1 class="text-2xl font-semibold text-fg">New template</h1>
		<p class="mt-1 text-fg-muted">
			{data.fromTitle
				? `From “${data.fromTitle}”. Take out what's specific to that article.`
				: 'What a new article starts with. Writers fill in the rest.'}
		</p>
	</header>
	{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	<Card>
		<TemplateForm
			template={data.template}
			orgs={data.orgs}
			categories={data.categories}
			errors={form?.errors ?? {}}
			submitLabel="Save template"
		/>
	</Card>
</div>

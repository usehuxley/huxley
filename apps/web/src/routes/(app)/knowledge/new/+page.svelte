<script lang="ts">
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { SvelteURLSearchParams } from 'svelte/reactivity';
	import { Card, Field, Select } from '@usehuxley/ui';
	import ArticleForm from '#lib/kb/ArticleForm.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	// Several templates may share a name, at different organizations.
	let options = $derived([
		{ value: '', label: 'Blank article' },
		...data.templates.map((t) => ({
			value: t.id,
			label: data.templates.some((o) => o.id !== t.id && o.name === t.name)
				? `${t.name} (${t.orgName})`
				: t.name
		}))
	]);
	let chosen = $derived(data.templates.find((t) => t.id === data.template?.id));

	/** Starts again from another template, keeping ?org. */
	function choose(id: string) {
		const params = new SvelteURLSearchParams(page.url.search);
		if (id) params.set('template', id);
		else params.delete('template');
		const query = params.toString();
		// eslint-disable-next-line svelte/no-navigation-without-resolve -- resolve() plus a query string
		void goto(resolve('/(app)/knowledge/new') + (query ? `?${query}` : ''), { replace: true });
	}
</script>

<svelte:head>
	<title>New article · Knowledge · Huxley</title>
</svelte:head>

<div class="mx-auto flex max-w-4xl flex-col gap-6">
	<header>
		<p class="text-sm">
			<a class="text-fg-muted hover:text-fg" href={resolve('/(app)/knowledge')}>Knowledge</a>
		</p>
		<h1 class="text-2xl font-semibold text-fg">New article</h1>
		<p class="mt-1 text-fg-muted">It starts as a draft: submit it for review when it's ready.</p>
	</header>
	{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	{#if data.templateMissing}
		<p class="text-sm text-warning" role="status">
			That template isn't there any more: start from another, or a blank article.
		</p>
	{/if}
	{#if data.templates.length > 0}
		<div class="flex flex-wrap items-end gap-3">
			<div class="w-72">
				<Field
					label="Start from"
					for="kb-template"
					hint="Choosing a template replaces what's in the form."
				>
					<Select
						id="kb-template"
						{options}
						value={data.template?.id ?? ''}
						onchange={(e: Event) => choose((e.currentTarget as HTMLSelectElement).value)}
					/>
				</Field>
			</div>
			{#if chosen?.description}
				<p class="pb-2 text-sm text-fg-muted">{chosen.description}</p>
			{/if}
		</div>
	{/if}
	<Card>
		{#key data.template?.id ?? ''}
			<ArticleForm
				orgs={data.orgs}
				categories={data.categories}
				start={data.template ?? undefined}
				errors={form?.errors ?? {}}
				submitLabel="Save draft"
			/>
		{/key}
	</Card>
</div>

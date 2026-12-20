<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Card } from '@usehuxley/ui';
	import TemplateForm from '#lib/kb/TemplateForm.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
</script>

<PageTitle title={`${data.template.name} · Templates · Knowledge`} />

<div class="flex flex-col gap-6">
	<header>
		<p class="text-sm">
			<a class="text-fg-muted hover:text-fg" href={resolve('/(app)/knowledge')}>Knowledge</a>
			<span class="text-fg-subtle">/</span>
			<a class="text-fg-muted hover:text-fg" href={resolve('/(app)/knowledge/templates')}>
				Templates
			</a>
		</p>
		<h1 class="text-2xl font-semibold text-fg">{data.template.name}</h1>
		<p class="mt-1 text-fg-muted">
			At {data.template.orgName}. Changing it doesn't change articles already started from it.
		</p>
	</header>
	{#if form?.message}<p class="text-sm text-danger" role="alert">{form.message}</p>{/if}
	<Card>
		<TemplateForm
			template={data.template}
			categories={data.categories}
			errors={form?.errors ?? {}}
			submitLabel="Save Template"
		/>
	</Card>
</div>

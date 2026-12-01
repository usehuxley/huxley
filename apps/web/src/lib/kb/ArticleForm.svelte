<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import BodyEditor from './BodyEditor.svelte';

	type Option = { value: string; label: string };
	let {
		article,
		start,
		orgs,
		categories,
		errors = {},
		submitLabel
	}: {
		/** The article being changed; none for a new one. */
		article?: {
			orgId: string;
			title: string;
			body: string;
			categoryId?: string | null;
			visibility: string;
			tags: string[];
			version: number;
		};
		/** A new article's starting values: a template's. */
		start?: {
			title: string;
			body: string;
			categoryId?: string | null;
			visibility: string;
			tags: string[];
		};
		/** Where a new article can go. */
		orgs: Option[];
		categories: Option[];
		errors?: Record<string, string>;
		submitLabel: string;
	} = $props();

	// A new article starts from a template's values, if one was chosen.
	// The form is remade (with {#key}) when they change.
	// svelte-ignore state_referenced_locally
	const values = article ?? start;
	let body = $state(values?.body ?? '');

	const visibilities: Option[] = [
		{ value: 'internal', label: 'Internal: technicians only' },
		{ value: 'clients', label: "Clients: also the organization's portal contacts" },
		{ value: 'public', label: 'Public: anyone on the portal' }
	];
</script>

<form method="POST" action="?/save" use:enhance class="flex flex-col gap-4">
	{#if article}
		<input type="hidden" name="version" value={article.version} />
	{/if}
	<div class="grid gap-4 sm:grid-cols-2">
		<Field label="Title" for="kb-title" error={errors.title} class="sm:col-span-2">
			<Input id="kb-title" name="title" required maxlength={300} value={values?.title ?? ''} />
		</Field>
		{#if !article}
			<Field
				label="Organization"
				for="kb-org"
				hint="Your MSP for shared know-how, or a client for its own documentation."
				error={errors.orgId}
			>
				<Select id="kb-org" name="orgId" options={orgs} />
			</Field>
		{/if}
		<Field label="Category" for="kb-category" error={errors.categoryId}>
			<Select
				id="kb-category"
				name="categoryId"
				options={[{ value: '', label: 'None' }, ...categories]}
				value={values?.categoryId ?? ''}
			/>
		</Field>
		<Field label="Who can see it" for="kb-visibility" error={errors.visibility}>
			<Select
				id="kb-visibility"
				name="visibility"
				options={visibilities}
				value={values?.visibility ?? 'internal'}
			/>
		</Field>
		<Field label="Tags" for="kb-tags" hint="Separated by commas" error={errors.tags}>
			<Input id="kb-tags" name="tags" value={values?.tags.join(', ') ?? ''} />
		</Field>
	</div>

	<BodyEditor bind:value={body} error={errors.body} />

	<div><Button type="submit" variant="primary">{submitLabel}</Button></div>
</form>

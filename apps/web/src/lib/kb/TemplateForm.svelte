<!--
	A knowledge template's form: its name and when to use it, and the values a
	new article starts with.
-->
<script lang="ts">
	import { enhance } from '$app/forms';
	import { Button, Field, Input, Select } from '@usehuxley/ui';
	import BodyEditor from './BodyEditor.svelte';

	type Option = { value: string; label: string };
	type Values = {
		key?: string;
		name: string;
		description: string;
		title: string;
		body: string;
		categoryId?: string | null;
		visibility: string;
		tags: string[];
		version?: number;
	};
	let {
		template,
		orgs = [],
		categories,
		errors = {},
		submitLabel
	}: {
		/** The template's values: one being changed (with `version`), or a new one's start. */
		template?: Values;
		/** Where a new template can go; none when changing one. */
		orgs?: Option[];
		categories: Option[];
		errors?: Record<string, string>;
		submitLabel: string;
	} = $props();

	// svelte-ignore state_referenced_locally
	let body = $state(template?.body ?? '');

	const visibilities: Option[] = [
		{ value: 'internal', label: 'Internal: technicians only' },
		{ value: 'clients', label: "Clients: also the organization's portal contacts" },
		{ value: 'public', label: 'Public: anyone on the portal' }
	];
</script>

<form method="POST" action="?/save" use:enhance class="flex flex-col gap-4">
	{#if template?.version !== undefined}
		<input type="hidden" name="version" value={template.version} />
	{/if}
	<div class="grid gap-4 sm:grid-cols-2">
		<Field label="Name" for="tpl-name" error={errors.name}>
			<Input id="tpl-name" name="name" required maxlength={100} value={template?.name ?? ''} />
		</Field>
		{#if template?.version !== undefined}
			<Field label="Key" for="tpl-key" hint="Packs and workflows name it by its key.">
				<Input id="tpl-key" value={template.key ?? ''} readonly />
			</Field>
		{:else}
			<Field
				label="Key"
				for="tpl-key"
				hint="Optional: made from the name if you leave it out. Packs and workflows name the template by it, so it can't change later."
				error={errors.key}
			>
				<Input
					id="tpl-key"
					name="key"
					maxlength={64}
					pattern="[a-z][a-z0-9\-]*"
					placeholder="known-issue"
				/>
			</Field>
		{/if}
		{#if orgs.length > 0}
			<Field
				label="Organization"
				for="tpl-org"
				hint="Articles here and below can use it."
				error={errors.orgId}
			>
				<Select id="tpl-org" name="orgId" options={orgs} />
			</Field>
		{/if}
		<Field
			label="When to use it"
			for="tpl-description"
			error={errors.description}
			class="sm:col-span-2"
		>
			<Input
				id="tpl-description"
				name="description"
				maxlength={500}
				value={template?.description ?? ''}
			/>
		</Field>
	</div>

	<fieldset class="flex flex-col gap-4 border-t border-border pt-4">
		<legend class="pr-2 text-sm font-medium text-fg">New articles start with</legend>
		<div class="grid gap-4 sm:grid-cols-2">
			<Field
				label="Title"
				for="tpl-title"
				hint="For example “How to: ”, for the writer to finish."
				error={errors.title}
				class="sm:col-span-2"
			>
				<Input id="tpl-title" name="title" maxlength={300} value={template?.title ?? ''} />
			</Field>
			<Field label="Category" for="tpl-category" error={errors.categoryId}>
				<Select
					id="tpl-category"
					name="categoryId"
					options={[{ value: '', label: 'None' }, ...categories]}
					value={template?.categoryId ?? ''}
				/>
			</Field>
			<Field label="Who can see it" for="tpl-visibility" error={errors.visibility}>
				<Select
					id="tpl-visibility"
					name="visibility"
					options={visibilities}
					value={template?.visibility ?? 'internal'}
				/>
			</Field>
			<Field label="Tags" for="tpl-tags" hint="Separated by commas" error={errors.tags}>
				<Input id="tpl-tags" name="tags" value={template?.tags.join(', ') ?? ''} />
			</Field>
		</div>
		<BodyEditor id="tpl-body" bind:value={body} error={errors.body} />
	</fieldset>

	<div><Button type="submit" variant="primary">{submitLabel}</Button></div>
</form>

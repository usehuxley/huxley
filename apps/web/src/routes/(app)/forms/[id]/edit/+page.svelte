<script lang="ts">
	import DraftBar from '#lib/library/DraftBar.svelte';
	import ItemTags from '#lib/tags/ItemTags.svelte';
	import { lintJson } from '#lib/workflows/yaml-lint.ts';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArrowLeft } from '@lucide/svelte';
	import {
		Badge,
		Button,
		Card,
		CodeEditor,
		Field,
		FormRenderer,
		Input,
		Select
	} from '@usehuxley/ui';
	import FormBuilder from '#lib/form-renderer/FormBuilder.svelte';
	import {
		builderFieldsOf,
		definitionOf,
		problemsOf,
		type BuilderField
	} from '#lib/form-renderer/builder.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let mode = $state<'builder' | 'json'>('builder');
	let fields = $state<BuilderField[]>([]);
	let schemaText = $state('');
	let uiText = $state('');
	let switchProblem = $state('');
	let canManage = $derived(data.user.grantedPermissions.includes('form:manage'));
	let canEdit = $derived(canManage && !data.form.archived);
	// Start from the saved draft (again after each save).
	$effect(() => {
		fields = builderFieldsOf(data.form.draftSchema, data.form.draftUi);
		schemaText = JSON.stringify(data.form.draftSchema, null, 2);
		uiText = JSON.stringify(data.form.draftUi, null, 2);
	});
	/** JSON with its keys sorted, to compare definitions. */
	const canonical = (value: unknown): string =>
		JSON.stringify(value, (_, v: unknown) =>
			v && typeof v === 'object' && !Array.isArray(v)
				? Object.fromEntries(
						Object.entries(v as Record<string, unknown>).sort(([a], [b]) => a.localeCompare(b))
					)
				: v
		);
	const tryParse = (text: string): unknown => {
		try {
			return JSON.parse(text);
		} catch {
			return undefined;
		}
	};
	let built = $derived(definitionOf(fields, data.form.draftUi));
	let problems = $derived(problemsOf(fields));
	// What gets saved and previewed: the builder's, or the JSON text.
	let schema = $derived(mode === 'builder' ? built.schema : tryParse(schemaText));
	let ui = $derived(mode === 'builder' ? built.ui : (tryParse(uiText) ?? {}));
	// The saved draft as the builder would write it (it tidies definitions).
	let savedBuilt = $derived(
		definitionOf(builderFieldsOf(data.form.draftSchema, data.form.draftUi), data.form.draftUi)
	);
	let unsaved = $derived(
		mode === 'builder'
			? canonical(built.schema) !== canonical(savedBuilt.schema) ||
					canonical(built.ui) !== canonical(savedBuilt.ui)
			: schema === undefined ||
					canonical(schema) !== canonical(data.form.draftSchema) ||
					canonical(ui) !== canonical(data.form.draftUi)
	);
	let preview = $state<Record<string, unknown>>({});
	const when = (v: string) => new Date(v).toLocaleString();
	// The preview looks choices up with the saved definition.
	const previewOptions = (name: string): string =>
		resolve('/(app)/forms/[id]/fields/[name]/options', { id: data.form.id, name });

	function toJson() {
		schemaText = JSON.stringify(built.schema, null, 2);
		uiText = JSON.stringify(built.ui, null, 2);
		switchProblem = '';
		mode = 'json';
	}

	function toBuilder() {
		const parsedSchema = tryParse(schemaText);
		const parsedUi = tryParse(uiText);
		if (parsedSchema === undefined || parsedUi === undefined) {
			switchProblem = 'Fix the JSON first.';
			return;
		}
		fields = builderFieldsOf(parsedSchema, parsedUi);
		switchProblem = '';
		mode = 'builder';
	}
</script>

<svelte:head>
	<title>Edit {data.form.name} · Forms · Huxley</title>
</svelte:head>

<div class="flex flex-col gap-6">
	<header>
		<a
			href={resolve('/(app)/forms/[id]', { id: data.form.id })}
			class="inline-flex items-center gap-1 text-sm text-fg-muted hover:text-fg"
		>
			<ArrowLeft size={14} />
			{data.form.name}
		</a>
		<h1 class="mt-2 text-2xl font-semibold text-fg">Edit form</h1>
		<p class="mt-1 text-sm text-fg-muted">
			Key <span class="font-mono">{data.form.key}</span>: workflows listen for it with
			<span class="font-mono">{`{ type: form, form: ${data.form.key} }`}</span>.
		</p>
		<ItemTags
			tags={data.tagging.tags}
			allTags={data.tagging.allTags}
			canEdit={canManage}
			canManageTags={data.user.grantedPermissions.includes('tag:manage')}
		/>
		<div class="mt-3">
			<DraftBar
				currentVersion={data.form.currentVersion}
				draftChanged={data.form.draftChanged}
				{unsaved}
				{canEdit}
				draftForm="fields-form"
				what="It's filled in as version {(data.form.currentVersion ?? 0) +
					1} from then on: here, in the portal and through its links."
				blocked={mode === 'builder' && problems.size > 0
					? 'Fix the fields first'
					: schema === undefined
						? 'Fix the JSON first'
						: undefined}
			/>
		</div>
	</header>
	{#if form?.message}<p class="text-sm text-fg" role="status">{form.message}</p>{/if}
	<div class="grid gap-6 md:grid-cols-2">
		<Card
			title="Fields"
			description="The draft: saving keeps it as a draft; publishing makes it what's filled in."
		>
			<!-- Not reset after saving: the builder's inputs follow form resets. -->
			<form
				method="POST"
				action="?/save"
				id="fields-form"
				use:enhance={() =>
					({ update }) =>
						update({ reset: false })}
				class="flex flex-col gap-3"
			>
				<input type="hidden" name="revision" value={data.form.revision} />
				<div class="flex items-center gap-2 text-sm" role="group" aria-label="Editor">
					<Button
						type="button"
						size="sm"
						variant={mode === 'builder' ? 'primary' : 'ghost'}
						aria-pressed={mode === 'builder'}
						onclick={toBuilder}
					>
						Fields
					</Button>
					<Button
						type="button"
						size="sm"
						variant={mode === 'json' ? 'primary' : 'ghost'}
						aria-pressed={mode === 'json'}
						onclick={toJson}
					>
						JSON
					</Button>
					{#if switchProblem}<span class="text-xs text-danger">{switchProblem}</span>{/if}
				</div>
				{#if mode === 'builder'}
					<FormBuilder bind:fields />
					<input type="hidden" name="schema" value={JSON.stringify(built.schema)} />
					<input type="hidden" name="ui" value={JSON.stringify(built.ui)} />
				{:else}
					<p class="text-sm font-medium text-fg">Schema</p>
					<CodeEditor
						id="schema"
						name="schema"
						label="Schema"
						language="json"
						lines={16}
						lint={lintJson}
						bind:value={schemaText}
					/>
					<p class="text-sm font-medium text-fg">UI hints</p>
					<CodeEditor
						id="ui"
						name="ui"
						label="UI hints"
						language="json"
						lines={6}
						lint={lintJson}
						bind:value={uiText}
					/>
					<p class="text-xs text-fg-muted">
						e.g. {`{ "order": ["name"], "notes": { "widget": "textarea", "help": "…" } }`}
					</p>
				{/if}
			</form>
		</Card>
		<Card title="Preview">
			{#if schema === undefined}
				<p class="text-sm text-fg-muted">The schema isn't valid JSON yet.</p>
			{:else}
				<FormRenderer
					{schema}
					{ui}
					bind:values={preview}
					idPrefix="preview"
					optionsUrl={previewOptions}
				/>
			{/if}
		</Card>
		<Card title="Details" description="These change at once, not with the next version.">
			<form method="POST" action="?/details" use:enhance class="flex flex-col gap-3">
				<Field label="Name" for="name">
					<Input id="name" name="name" value={data.form.name} required maxlength={200} />
				</Field>
				<Field label="Description" for="description">
					<Input id="description" name="description" value={data.form.description ?? ''} />
				</Field>
				<Field
					label="Offered as an Action on"
					for="actionFor"
					hint="Run from that record's page, with the record passed to the workflow as trigger.context."
				>
					<Select
						id="actionFor"
						name="actionFor"
						value={data.form.actionFor ?? ''}
						options={[
							{ value: '', label: 'Nothing (fill it in from Forms)' },
							{ value: 'client', label: 'Clients' },
							{ value: 'contact', label: 'Contacts' },
							{ value: 'ticket', label: 'Tickets' }
						]}
					/>
				</Field>
				<div class="flex flex-wrap items-end gap-4">
					<label class="flex items-center gap-2 text-sm text-fg">
						<input type="checkbox" name="portal" checked={data.form.portal} />
						Offer in the client portal
					</label>
					<Field
						label="Portal category"
						for="portalCategory"
						hint="Groups forms in the portal, e.g. Accounts"
					>
						<Input
							id="portalCategory"
							name="portalCategory"
							value={data.form.portalCategory ?? ''}
							maxlength={60}
							class="w-56"
						/>
					</Field>
				</div>
				{#if canEdit}
					<div><Button type="submit" variant="secondary">Save details</Button></div>
				{/if}
			</form>
			<form
				method="POST"
				action={data.form.archived ? '?/restore' : '?/archive'}
				use:enhance
				class="mt-3"
			>
				<Button type="submit" variant="ghost">{data.form.archived ? 'Restore' : 'Archive'}</Button>
			</form>
		</Card>
		<Card title="Versions">
			{#if data.versions.length === 0}
				<p class="text-sm text-fg-muted">Not published yet: it can't be filled in.</p>
			{/if}
			<ul class="flex flex-col gap-2 text-sm" aria-label="Versions">
				{#each data.versions as v (v.version)}
					<li>
						<span class="font-medium text-fg">Version {v.version}</span>
						{#if v.version === data.form.currentVersion}<Badge tone="success">Live</Badge>{/if}
						<span class="text-fg-muted">· {when(v.createdAt)}</span>
						{#if v.notes}<p class="text-fg-muted">{v.notes}</p>{/if}
					</li>
				{/each}
			</ul>
		</Card>
	</div>
	<Card
		title="Public links"
		description="Anyone with a link can fill this form in without signing in. Their runs act as each workflow's run-as account."
	>
		{#if form && 'linkToken' in form && form.linkToken}
			<div class="mb-3 flex flex-col gap-1 text-sm" role="status">
				<p class="text-fg">The link, shown once:</p>
				<pre
					class="overflow-x-auto rounded-control bg-surface-sunken p-2 font-mono text-xs"
					data-testid="form-link">{data.origin}/f/{form.linkToken}</pre>
			</div>
		{/if}
		{#if data.links.length}
			<ul class="mb-3 flex flex-col divide-y divide-border text-sm" aria-label="Public links">
				{#each data.links as link (link.id)}
					<li class="flex items-center justify-between gap-3 py-2">
						<span class="min-w-0">
							<span class="text-fg">{link.name}</span>
							<span class="text-xs text-fg-muted">
								{#if link.revokedAt}· turned off{:else if link.expiresAt}· until {when(
										link.expiresAt
									)}{/if}
								· last used {link.lastUsedAt ? when(link.lastUsedAt) : 'never'}
							</span>
						</span>
						{#if !link.revokedAt}
							<form method="POST" action="?/revokeLink" use:enhance>
								<input type="hidden" name="linkId" value={link.id} />
								<Button type="submit" size="sm" variant="danger">Turn off</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
		<form method="POST" action="?/link" use:enhance class="flex flex-wrap items-end gap-3">
			<Field label="Link name" for="link-name" hint="Who it's for, e.g. Contoso staff">
				<Input id="link-name" name="name" required maxlength={200} />
			</Field>
			<Field label="Expires (optional)" for="link-expires">
				<Input id="link-expires" name="expiresAt" type="datetime-local" />
			</Field>
			<Button type="submit" variant="secondary">Make a link</Button>
		</form>
	</Card>

	<Card title="Recent submissions">
		{#if data.submissions.length === 0}
			<p class="text-sm text-fg-muted">None yet.</p>
		{:else}
			<ul class="flex flex-col gap-2 text-sm" aria-label="Submissions">
				{#each data.submissions as s (s.id)}
					<li>
						<span class="text-fg">{when(s.createdAt)}</span>
						<span class="text-fg-muted">· {s.runIds.length} run(s)</span>
						{#each s.runIds as run (run)}
							<a
								href={resolve('/(app)/runs/[id]', { id: run })}
								class="ml-2 text-accent hover:underline"
							>
								run
							</a>
						{/each}
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

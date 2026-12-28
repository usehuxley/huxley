<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { menuButton } from '#lib/lists/menu.ts';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import {
		Archive,
		ArchiveRestore,
		ChevronRight,
		ClipboardList,
		Code,
		Ellipsis,
		ExternalLink,
		Eye,
		History,
		Link2,
		Pencil,
		PencilRuler,
		Trash2
	} from '@lucide/svelte';
	import DeleteItemDialog from '#lib/lists/DeleteItemDialog.svelte';
	import CanvasModes from '#lib/library/CanvasModes.svelte';
	import { Popover } from 'bits-ui';
	import { untrack } from 'svelte';
	import {
		Badge,
		Button,
		CodeEditor,
		Dialog,
		Drawer,
		Field,
		FormRenderer,
		Input,
		Select,
		toast,
		tray
	} from '@usehuxley/ui';
	import DraftBar from '#lib/library/DraftBar.svelte';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import { syntaxProblems } from '#lib/workflows/yaml-lint.ts';
	import { formYaml, specOf } from '#lib/forms/yaml.ts';
	import FormDesigner from '#lib/forms/designer/FormDesigner.svelte';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import {
		builderFieldsOf,
		definitionOf,
		problemsOf,
		type BuilderField
	} from '#lib/form-renderer/builder.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let item = $derived(data.form);

	$effect(() => {
		tray.open({
			key: `form:${item.id}`,
			kind: 'other',
			href: `/forms/${item.id}/edit`,
			title: item.name,
			subtitle: 'Form'
		});
	});

	let canManage = $derived(data.user.grantedPermissions.includes('form:manage'));
	let canEdit = $derived(canManage && !item.archived);

	// The designer's fields, or the YAML (`schema` and `ui`): both edit the draft.
	let mode = $state<'designer' | 'yaml'>('designer');
	let fields = $state<BuilderField[]>([]);
	let yamlText = $state('');
	let selected = $state<number | null>(null);
	let picking = $state<number | null>(null);
	// Start from the saved draft (again after each save).
	$effect(() => {
		fields = builderFieldsOf(item.draftSchema, item.draftUi);
		yamlText = formYaml(item.draftSchema, item.draftUi);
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
	let built = $derived(definitionOf(fields, item.draftUi));
	let problems = $derived(problemsOf(fields, data.lookupActions ?? undefined));
	// What gets saved and previewed: the designer's, or the YAML text.
	let typed = $derived(mode === 'yaml' ? specOf(yamlText) : undefined);
	let schema = $derived(mode === 'designer' ? built.schema : typed?.schema);
	let ui = $derived(mode === 'designer' ? built.ui : (typed?.ui ?? {}));
	// The saved draft as the designer would write it (it tidies definitions).
	let savedBuilt = $derived(
		definitionOf(builderFieldsOf(item.draftSchema, item.draftUi), item.draftUi)
	);
	let unsaved = $derived(
		mode === 'designer'
			? canonical(built.schema) !== canonical(savedBuilt.schema) ||
					canonical(built.ui) !== canonical(savedBuilt.ui)
			: schema === undefined ||
					canonical(schema) !== canonical(item.draftSchema) ||
					canonical(ui) !== canonical(item.draftUi)
	);
	// Leaving the page keeps the edits; they're back when it opens again.
	const kept = keepUnsaved({
		key: () => `form:${item.id}`,
		revision: () => item.revision,
		unsaved: () => unsaved,
		value: () => ({ mode, fields, yamlText }),
		restore: (v) => {
			mode = v.mode === 'yaml' ? 'yaml' : 'designer';
			fields = v.fields;
			yamlText = v.yamlText ?? formYaml(item.draftSchema, item.draftUi);
		}
	});
	function discard() {
		fields = builderFieldsOf(item.draftSchema, item.draftUi);
		yamlText = formYaml(item.draftSchema, item.draftUi);
		selected = null;
		picking = null;
		kept.discard();
	}
	let blocked = $derived(
		mode === 'designer' && problems.size > 0
			? 'Fix the fields first'
			: schema === undefined
				? 'Fix the YAML first'
				: undefined
	);
	let preview = $state<Record<string, unknown>>({});
	const when = (v: string) => new Date(v).toLocaleString();
	// The preview looks choices up with the saved definition.
	const previewOptions = (name: string): string =>
		resolve('/(app)/forms/[id]/fields/[name]/options', { id: item.id, name });

	// The designer fills the form in when previewing.
	let previewing = $state(false);
	type CanvasMode = 'design' | 'code' | 'preview';
	let canvasMode: CanvasMode = $derived(
		mode === 'yaml' ? 'code' : previewing ? 'preview' : 'design'
	);
	function switchTo(next: CanvasMode) {
		if (next === 'code') {
			toYaml();
			return;
		}
		if (mode === 'yaml' && !toDesigner()) return;
		previewing = next === 'preview';
	}

	function toYaml() {
		yamlText = formYaml(built.schema, built.ui);
		mode = 'yaml';
	}
	function toDesigner() {
		const parsed = specOf(yamlText);
		if (!parsed) {
			toast.push({ title: 'Fix the YAML first.', tone: 'danger' });
			return false;
		}
		fields = builderFieldsOf(parsed.schema, parsed.ui);
		selected = null;
		picking = null;
		mode = 'designer';
		return true;
	}

	// Where it's filed, for the breadcrumb.
	let crumbs = $derived.by(() => {
		const out: { id: string; name: string }[] = [];
		let at = data.folders.find((f) => f.id === item.folderId);
		while (at) {
			out.unshift({ id: at.id, name: at.name });
			const parent = at.parentId;
			at = parent ? data.folders.find((f) => f.id === parent) : undefined;
		}
		return out;
	});

	let versionsOpen = $state(false);
	let submissionsOpen = $state(false);
	let linksOpen = $state(false);
	let signupFormId = $state('');
	/** The published form's text fields, which a sign-up can take its values from. */
	let textFields = $derived.by(() => {
		const props = (
			item.schema as { properties?: Record<string, { type?: unknown; title?: unknown }> }
		)?.properties;
		return Object.entries(props ?? {})
			.filter(
				([, p]) => p.type === 'string' || (Array.isArray(p.type) && p.type.includes('string'))
			)
			.map(([name, p]) => ({ value: name, label: typeof p.title === 'string' ? p.title : name }));
	});
	let moreOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	let saveForm = $state<HTMLFormElement>();

	// Every action's message, as a toast (the editor has no room for a status line).
	$effect(() => {
		const message = form && 'message' in form ? form.message : undefined;
		if (typeof message === 'string' && message) {
			const tone = page.status >= 400 ? 'danger' : 'success';
			// Pushing reads the toasts: untracked, or each push would run this again.
			untrack(() => toast.push({ title: message, tone }));
		}
	});
	const keep =
		() =>
		async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) =>
			update({ reset: false });

	function onkeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && canEdit) {
			e.preventDefault();
			if (unsaved && !blocked) saveForm?.requestSubmit();
		}
	}
	const menuItem = menuButton();
	const ACTION_FOR = [
		{ value: '', label: 'Nothing (fill it in from Forms)' },
		{ value: 'client', label: 'Clients' },
		{ value: 'contact', label: 'Contacts' },
		{ value: 'ticket', label: 'Tickets' }
	];
</script>

<PageTitle title={`${item.name} · Forms`} />

<svelte:window {onkeydown} />

<!-- What Save draft submits: the designer's definition, or the YAML's (as JSON). -->
<form
	bind:this={saveForm}
	method="POST"
	action="?/save"
	id="fields-form"
	class="hidden"
	use:enhance={keep}
>
	<input type="hidden" name="revision" value={item.revision} />
	<input type="hidden" name="schema" value={schema === undefined ? '' : JSON.stringify(schema)} />
	<input type="hidden" name="ui" value={JSON.stringify(ui)} />
</form>

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<header
		class="flex flex-wrap items-center gap-x-5 gap-y-3 border-b border-border bg-surface px-4 pt-2.5 pb-3 md:px-[18px]"
	>
		<div class="min-w-0 flex-[1_1_22rem]">
			<nav aria-label="Breadcrumb" class="flex flex-wrap items-center gap-0.5 text-[13px]">
				<a
					href={resolve('/(app)/forms')}
					class="rounded px-1 py-0.5 font-semibold text-fg-subtle hover:bg-surface-sunken hover:text-accent"
				>
					Forms
				</a>
				{#each crumbs as crumb (crumb.id)}
					<ChevronRight size={13} class="text-fg-subtle" />
					<!-- eslint-disable svelte/no-navigation-without-resolve -->
					<a
						href={`${resolve('/(app)/forms')}?folder=${crumb.id}`}
						class="rounded px-1 py-0.5 font-semibold text-fg-subtle hover:bg-surface-sunken hover:text-accent"
					>
						{crumb.name}
					</a>
					<!-- eslint-enable svelte/no-navigation-without-resolve -->
				{/each}
			</nav>
			<div class="flex flex-wrap items-center gap-2">
				<h1 class="mr-0.5 text-[21px] leading-tight font-extrabold tracking-tight text-fg">
					{item.name}
				</h1>
				{#if canEdit}
					<button
						type="button"
						class="grid size-7 place-items-center rounded-control text-fg-subtle hover:bg-surface-sunken hover:text-fg"
						aria-label="Rename or describe the form"
						title="Name and Description"
						onclick={() => (renameOpen = true)}
					>
						<Pencil size={14} />
					</button>
				{/if}
				<code class="rounded bg-surface-sunken px-1.5 py-0.5 font-mono text-xs text-fg">
					{item.key}
				</code>
				<!-- Where the workflow editor shows it: by the name. -->
				{#if item.archived}
					<Badge tone="neutral">Archived</Badge>
				{:else if item.currentVersion}
					<Badge tone="success">Version {item.currentVersion} published</Badge>
				{:else}
					<Badge tone="warning">Not published</Badge>
				{/if}
				{#if item.currentVersion && item.draftChanged && !unsaved}
					<Badge tone="warning">Draft not published</Badge>
				{/if}
				{#if problems.size > 0 && mode === 'designer'}
					<Badge tone="warning">
						{problems.size} field{problems.size === 1 ? '' : 's'} to fix
					</Badge>
				{/if}
			</div>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<Button variant="secondary" size="sm" onclick={() => (submissionsOpen = true)}>
				<ClipboardList size={15} /> Submissions
			</Button>
			<TagsButton
				tags={data.tagging.tags}
				allTags={data.tagging.allTags}
				canEdit={canManage}
				canManageTags={data.user.grantedPermissions.includes('tag:manage')}
				noun="form"
			/>
			<Button variant="secondary" size="sm" onclick={() => (versionsOpen = true)}>
				<History size={15} /> Versions
			</Button>
			<DraftBar
				currentVersion={item.currentVersion}
				draftChanged={item.draftChanged}
				{unsaved}
				{canEdit}
				ondiscard={discard}
				draftForm="fields-form"
				badges={false}
				what="It's filled in as version {(item.currentVersion ?? 0) +
					1} from then on: here, in the portal and through its links."
				{blocked}
			/>
			<Popover.Root bind:open={moreOpen}>
				<Popover.Trigger
					class="grid size-9 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-fg"
					aria-label="More"
				>
					<Ellipsis size={18} />
				</Popover.Trigger>
				<Popover.Portal>
					<Popover.Content
						align="end"
						sideOffset={6}
						class="z-50 flex min-w-60 flex-col rounded-card border border-border-strong bg-surface-raised p-1.5 shadow-overlay"
					>
						<button
							type="button"
							class={menuItem}
							onclick={() => {
								moreOpen = false;
								linksOpen = true;
							}}
						>
							<Link2 size={15} class="text-fg-subtle" /> Public Links…
							<span class="ml-auto text-xs text-fg-subtle">
								{data.links.filter((l) => !l.revokedAt).length || 'None'}
							</span>
						</button>
						<a href={resolve('/(app)/forms/[id]', { id: item.id })} class={menuItem}>
							<ExternalLink size={15} class="text-fg-subtle" /> Fill It In
						</a>
						{#if canManage}
							<form
								method="POST"
								action={item.archived ? '?/restore' : '?/archive'}
								use:enhance={() => {
									moreOpen = false;
									return keep();
								}}
							>
								<button type="submit" class={menuButton(item.archived ? 'default' : 'archive')}>
									{#if item.archived}
										<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
									{:else}
										<Archive size={15} /> Archive
									{/if}
								</button>
							</form>
							{#if !item.system}
								<button
									type="button"
									class={menuButton('delete')}
									onclick={() => {
										moreOpen = false;
										deleteOpen = true;
									}}
								>
									<Trash2 size={15} /> Delete…
								</button>
							{/if}
						{/if}
					</Popover.Content>
				</Popover.Portal>
			</Popover.Root>
		</div>
	</header>

	{#if mode === 'designer'}
		<FormDesigner
			bind:fields
			bind:selected
			bind:picking
			readonly={!canEdit}
			title={item.name}
			description={item.description}
			{problems}
			schema={built.schema}
			ui={built.ui}
			optionsUrl={previewOptions}
			lookupActions={data.lookupActions}
			{overview}
			preview={previewing}
			corner={modes}
		/>
	{:else}
		<div
			class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
		>
			<div class="flex min-h-[28rem] min-w-0 flex-col gap-3 bg-surface p-3 lg:min-h-0">
				<div class="flex justify-end">{@render modes()}</div>
				<p class="text-sm text-fg-muted">
					<span class="font-mono">schema</span> is a JSON Schema of the answers;
					<span class="font-mono">ui</span> holds hints, e.g. the fields'
					<span class="font-mono">order</span>, a field's <span class="font-mono">widget</span>, and
					headers and callouts.
				</p>
				<div class="min-h-[24rem] flex-1 lg:min-h-0">
					<CodeEditor
						id="definition"
						label="Definition"
						language="yaml"
						lines={24}
						fill
						lint={syntaxProblems}
						readonly={!canEdit}
						bind:value={yamlText}
					/>
				</div>
			</div>
			<aside
				class="flex min-h-0 flex-col overflow-y-auto border-t border-border bg-surface px-[18px] pt-4 pb-5 lg:border-t-0 lg:border-l"
				aria-label="Preview"
			>
				<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Preview</p>
				<h2 class="mb-3 text-[17px] font-extrabold tracking-tight text-fg">As It's Filled In</h2>
				{#if schema === undefined}
					<p class="text-sm text-fg-muted">
						The YAML needs a <span class="font-mono">schema</span> map first.
					</p>
				{:else}
					<FormRenderer
						{schema}
						{ui}
						bind:values={preview}
						idPrefix="preview"
						optionsUrl={previewOptions}
					/>
				{/if}
			</aside>
		</div>
	{/if}
</div>

{#snippet modes()}
	<CanvasModes
		value={canvasMode}
		options={[
			{ value: 'design', label: 'Design', Icon: PencilRuler },
			{ value: 'code', label: 'Code', Icon: Code },
			{ value: 'preview', label: 'Preview', Icon: Eye }
		]}
		onselect={switchTo}
	/>
{/snippet}

{#snippet sectionTitle(text: string)}
	<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">{text}</h3>
{/snippet}

{#snippet overview()}
	<div class="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-[18px] pt-4 pb-5">
		<div>
			<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Form</p>
			<h2 class="text-[17px] font-extrabold tracking-tight text-fg">Settings</h2>
			<p class="mt-0.5 text-[12.5px] text-fg-muted">
				{canEdit
					? 'Select a field to edit it, or add one with +. Drag fields to move them.'
					: 'Select a field to see its settings.'}
			</p>
		</div>

		{#if problems.size > 0}
			<div class="rounded-card bg-warning/10 px-3 py-2.5 text-[13px] text-fg" role="status">
				<p class="font-semibold">
					{problems.size} field{problems.size === 1 ? '' : 's'} to fix before saving
				</p>
				<ul class="mt-1 ml-4 flex list-disc flex-col gap-0.5" aria-label="Problems">
					{#each [...problems] as [i, problem] (i)}
						<li>
							<button
								type="button"
								class="font-semibold underline underline-offset-2"
								onclick={() => (selected = i)}
							>
								{fields[i]?.label.trim() || fields[i]?.name}
							</button>: {problem}
						</li>
					{/each}
				</ul>
			</div>
		{/if}

		<section class="flex flex-col gap-3">
			{@render sectionTitle('Details')}
			<p class="-mt-1 text-[12.5px] text-fg-muted">
				These change at once, not with the next version.
			</p>
			<form method="POST" action="?/details" use:enhance={keep} class="flex flex-col gap-3">
				<fieldset class="flex flex-col gap-3" disabled={!canEdit}>
					<Field label="Name" for="name">
						<Input id="name" name="name" value={item.name} required maxlength={200} />
					</Field>
					<Field label="Description" for="description" hint="Shown under the name.">
						<Input id="description" name="description" value={item.description ?? ''} />
					</Field>
					<Field
						label="Offered as an Action on"
						for="actionFor"
						hint="Run from that record's page, with the record passed to the workflow as trigger.context."
					>
						<Select
							id="actionFor"
							name="actionFor"
							value={item.actionFor ?? ''}
							options={ACTION_FOR}
						/>
					</Field>
					<label class="flex items-center gap-2 text-sm text-fg">
						<input type="checkbox" name="portal" checked={item.portal} />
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
							value={item.portalCategory ?? ''}
							maxlength={60}
						/>
					</Field>
				</fieldset>
				{#if canEdit}
					<div><Button type="submit" variant="secondary" size="sm">Save Details</Button></div>
				{/if}
			</form>
		</section>

		<section class="flex flex-col gap-1.5 text-[13px]">
			{@render sectionTitle('In Workflows')}
			<p class="text-fg-muted">
				Workflows start when it's submitted with the trigger
				<code class="font-mono text-fg">{`{ type: form, form: ${item.key} }`}</code>, and read each
				answer as <code class="font-mono text-fg">inputs.&lt;name&gt;</code> (the record it was run
				from, if any, is <code class="font-mono text-fg">trigger.context</code>).
			</p>
		</section>
	</div>
{/snippet}

<Drawer
	bind:open={versionsOpen}
	title="Versions"
	description="{item.name} · {data.versions.length} published"
>
	{#if data.versions.length === 0}
		<p class="text-sm text-fg-muted">Not published yet: it can't be filled in.</p>
	{/if}
	<ul class="flex flex-col gap-3 text-sm" aria-label="Versions">
		{#each data.versions as v (v.version)}
			<li>
				<span class="font-medium text-fg">Version {v.version}</span>
				{#if v.version === item.currentVersion}<Badge tone="success">Live</Badge>{/if}
				<span class="text-fg-muted">· {when(v.createdAt)}</span>
				{#if v.notes}<p class="text-fg-muted">{v.notes}</p>{/if}
			</li>
		{/each}
	</ul>
	{#snippet footer()}
		<Button variant="primary" onclick={() => (versionsOpen = false)}>Done</Button>
	{/snippet}
</Drawer>

<Drawer bind:open={submissionsOpen} title="Recent Submissions" description={item.name}>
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
	{#snippet footer()}
		<Button variant="primary" onclick={() => (submissionsOpen = false)}>Done</Button>
	{/snippet}
</Drawer>

<Drawer
	bind:open={linksOpen}
	title="Public Links"
	description="Anyone with a link can fill this form in without signing in. Their runs act as each workflow's run-as account."
>
	<div class="flex flex-col gap-4">
		{#if form && 'linkToken' in form && form.linkToken}
			<div class="flex flex-col gap-1 text-sm" role="status">
				<p class="text-fg">The link, shown once:</p>
				<pre
					class="overflow-x-auto rounded-control bg-surface-sunken p-2 font-mono text-xs"
					data-testid="form-link">{data.origin}/f/{form.linkToken}</pre>
			</div>
		{/if}
		{#if data.links.length}
			<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Public links">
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
						{#if !link.revokedAt && canManage}
							<form method="POST" action="?/revokeLink" use:enhance={keep}>
								<input type="hidden" name="linkId" value={link.id} />
								<Button type="submit" size="sm" variant="danger">Turn Off</Button>
							</form>
						{/if}
					</li>
				{/each}
			</ul>
		{:else}
			<p class="text-sm text-fg-muted">No links yet.</p>
		{/if}
		{#if canManage}
			<form
				method="POST"
				action="?/link"
				use:enhance
				class="flex flex-col gap-3 border-t border-border pt-4"
			>
				<Field label="Link name" for="link-name" hint="Who it's for, e.g. Contoso staff">
					<Input id="link-name" name="name" required maxlength={200} />
				</Field>
				<Field label="Expires (optional)" for="link-expires">
					<Input id="link-expires" name="expiresAt" type="datetime-local" />
				</Field>
				{#if data.signupForms.length}
					<Field
						label="Marketing Sign-Up (optional)"
						for="link-signup"
						hint="Also shows this sign-up form's consent text by a box to tick. People who tick it are signed up for marketing email, with its confirmation email."
					>
						<Select
							id="link-signup"
							name="signupFormId"
							bind:value={signupFormId}
							options={[{ value: '', label: 'None' }, ...data.signupForms]}
						/>
					</Field>
					{#if signupFormId}
						<div class="grid gap-3 sm:grid-cols-2">
							<Field label="Email Field" for="link-signup-email" required>
								<Select
									id="link-signup-email"
									name="signupEmail"
									options={textFields}
									value={textFields.find((f) => /e-?mail/i.test(f.value))?.value ?? ''}
								/>
							</Field>
							<Field label="First Name Field" for="link-signup-first">
								<Select
									id="link-signup-first"
									name="signupFirstName"
									options={[{ value: '', label: 'None' }, ...textFields]}
								/>
							</Field>
							<Field label="Last Name Field" for="link-signup-last">
								<Select
									id="link-signup-last"
									name="signupLastName"
									options={[{ value: '', label: 'None' }, ...textFields]}
								/>
							</Field>
							<Field label="Company Field" for="link-signup-company">
								<Select
									id="link-signup-company"
									name="signupCompany"
									options={[{ value: '', label: 'None' }, ...textFields]}
								/>
							</Field>
						</div>
					{/if}
				{/if}
				<div><Button type="submit" variant="secondary">Make a Link</Button></div>
			</form>
		{/if}
	</div>
	{#snippet footer()}
		<Button variant="primary" onclick={() => (linksOpen = false)}>Done</Button>
	{/snippet}
</Drawer>

<Dialog
	bind:open={renameOpen}
	title="Name and Description"
	description="These change at once, not with the next version."
>
	<form
		method="POST"
		action="?/details"
		id="rename-form"
		class="flex flex-col gap-4"
		use:enhance={() =>
			async ({ result, update }) => {
				await update({ reset: false });
				if (result.type === 'success') renameOpen = false;
			}}
	>
		<!-- The details are saved together: where it's offered stays as it is. -->
		<input type="hidden" name="actionFor" value={item.actionFor ?? ''} />
		{#if item.portal}<input type="hidden" name="portal" value="on" />{/if}
		<input type="hidden" name="portalCategory" value={item.portalCategory ?? ''} />
		<Field label="Name" for="rename-name">
			<Input id="rename-name" name="name" required maxlength={200} value={item.name} />
		</Field>
		<Field label="Description" for="rename-description" hint="Shown under the name.">
			<textarea
				id="rename-description"
				name="description"
				rows="3"
				maxlength="2000"
				class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg focus:border-accent focus:outline-none"
				>{item.description ?? ''}</textarea
			>
		</Field>
	</form>
	{#snippet footer()}
		<Button variant="secondary" onclick={() => (renameOpen = false)}>Cancel</Button>
		<Button type="submit" form="rename-form" variant="primary">Save</Button>
	{/snippet}
</Dialog>

<DeleteItemDialog
	bind:open={deleteOpen}
	noun="form"
	id={item.id}
	name={item.name}
	consequence="Its links and submissions are deleted too."
/>

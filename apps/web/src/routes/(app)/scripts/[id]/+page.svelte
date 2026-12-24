<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { menuButton } from '#lib/lists/menu.ts';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Archive, ArchiveRestore, History, Plus, Trash2, TriangleAlert, X } from '@lucide/svelte';
	import DeleteItemDialog from '#lib/lists/DeleteItemDialog.svelte';
	import { Badge, Button, CodeEditor, FormRenderer, tray } from '@usehuxley/ui';
	import DraftBar from '#lib/library/DraftBar.svelte';
	import EditorHeader from '#lib/library/EditorHeader.svelte';
	import RenameDialog from '#lib/library/RenameDialog.svelte';
	import VersionsDrawer from '#lib/library/VersionsDrawer.svelte';
	import { crumbsOf, toastMessages } from '#lib/library/editor.svelte.ts';
	import { fromPack } from '#lib/packs/origin.ts';
	import TagsButton from '#lib/tags/TagsButton.svelte';
	import ScriptApprovals from '#lib/agents/ScriptApprovals.svelte';
	import RunOnDevices from '#lib/agents/RunOnDevices.svelte';
	import SecretBindings from '#lib/agents/SecretBindings.svelte';
	import { editorLanguage, lintParameters, scriptWords } from '#lib/scripts/editor.ts';
	import { keepUnsaved } from '#lib/library/unsaved.svelte.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let script = $derived(data.script);
	let canManage = $derived(data.user.grantedPermissions.includes('script:manage'));
	let canEdit = $derived(canManage && !script.archived);

	$effect(() => {
		tray.open({
			key: `script:${script.id}`,
			kind: 'other',
			href: `/scripts/${script.id}`,
			title: script.name,
			subtitle: 'Script'
		});
	});
	toastMessages(() => form);

	// What's being edited: the draft (again after a save; kept if a save fails).
	let savedParameters = $derived(JSON.stringify(script.draft.parameters, null, 2));
	type Slot = {
		name: string;
		description?: string | null;
		allowedItems?: string[];
		bound?: boolean;
	};
	const slotsText = (list: Slot[]) =>
		JSON.stringify(
			list.map((s) => ({
				name: s.name,
				description: s.description || null,
				...(s.allowedItems?.length ? { allowedItems: [...s.allowedItems].sort() } : {}),
				...(s.bound ? { bound: true } : {})
			}))
		);
	// Vault items a slot may be limited to (those you can see), by ID.
	let vaultById = $derived(new Map(data.vaultItems.map((i) => [i.id, i])));
	const itemLabel = (id: string) => {
		const item = vaultById.get(id);
		return item ? `${item.name} · ${item.orgName}` : `Vault item ${id.slice(0, 8)}…`;
	};
	const MAX_ALLOWED = 20;
	function allow(slot: Slot, id: string) {
		if (!id || slot.allowedItems?.includes(id)) return;
		slot.allowedItems = [...(slot.allowedItems ?? []), id];
	}
	function disallow(slot: Slot, id: string) {
		slot.allowedItems = (slot.allowedItems ?? []).filter((i) => i !== id);
	}
	let savedSecrets = $derived(slotsText(script.draft.secrets ?? []));
	let source = $state('');
	let parametersText = $state('');
	let secrets = $state<Slot[]>([]);
	$effect(() => {
		const failed = form && 'source' in form;
		source = failed && typeof form.source === 'string' ? form.source : script.draft.source;
		parametersText =
			failed && typeof form.parametersText === 'string' ? form.parametersText : savedParameters;
		secrets =
			failed && typeof form.secretsText === 'string'
				? (JSON.parse(form.secretsText) as Slot[])
				: (script.draft.secrets ?? []).map((s) => ({
						...s,
						allowedItems: [...(s.allowedItems ?? [])]
					}));
	});
	let secretsText = $derived(slotsText(secrets));
	let unsaved = $derived(
		source !== script.draft.source ||
			parametersText !== savedParameters ||
			secretsText !== savedSecrets
	);
	const SLOT_NAME = /^[a-z][a-z0-9_]{0,63}$/;
	let slotProblem = $derived.by(() => {
		const names = secrets.map((s) => s.name.trim());
		if (names.some((n) => !SLOT_NAME.test(n)))
			return 'A secret’s name starts with a lowercase letter, then lowercase letters, digits or underscores.';
		if (new Set(names).size !== names.length) return 'Two secrets have the same name.';
		return undefined;
	});
	// Leaving the page keeps the edits; they're back when it opens again.
	const kept = keepUnsaved({
		key: () => `script:${script.id}`,
		revision: () => script.revision,
		unsaved: () => unsaved,
		value: () => ({ source, parametersText, secretsText }),
		restore: (v) => {
			source = v.source;
			parametersText = v.parametersText;
			if (typeof v.secretsText === 'string') secrets = JSON.parse(v.secretsText) as Slot[];
		}
	});
	function discard() {
		source = script.draft.source;
		parametersText = savedParameters;
		secrets = (script.draft.secrets ?? []).map((s) => ({
			...s,
			allowedItems: [...(s.allowedItems ?? [])]
		}));
		kept.discard();
	}
	const tryParse = (text: string): unknown => {
		try {
			return JSON.parse(text);
		} catch {
			return undefined;
		}
	};
	let preview = $state<Record<string, unknown>>({});
	let previewSchema = $derived(tryParse(parametersText));
	let language = $derived(
		script.language === 'pwsh'
			? 'PowerShell 7'
			: script.language === 'javascript'
				? 'JavaScript (Node.js)'
				: 'Python 3'
	);

	// The source or the parameters, in the editor's place.
	let tab = $state<'source' | 'parameters' | 'secrets'>('source');
	let versionsOpen = $state(false);
	let renameOpen = $state(false);
	let deleteOpen = $state(false);
	let saveForm = $state<HTMLFormElement>();
	let draftHref = $derived(resolve('/(app)/scripts/[id]', { id: script.id }));

	function onkeydown(e: KeyboardEvent) {
		if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && canEdit) {
			e.preventDefault();
			if (unsaved && previewSchema !== undefined && !slotProblem) saveForm?.requestSubmit();
		}
	}
</script>

<PageTitle title={`${script.name} · Scripts`} />

<svelte:window {onkeydown} />

<!-- What Save draft submits. -->
<form
	bind:this={saveForm}
	method="POST"
	action="?/save"
	id="draft-form"
	class="hidden"
	use:enhance={() =>
		({ update }) =>
			update({ reset: false })}
>
	<input type="hidden" name="revision" value={script.revision} />
	<input type="hidden" name="source" value={source} />
	<input type="hidden" name="parameters" value={parametersText} />
	<input type="hidden" name="secrets" value={secretsText} />
</form>

<div class="flex min-h-0 flex-1 flex-col lg:h-[calc(100dvh-3.5rem)] lg:flex-none">
	<EditorHeader
		section="Scripts"
		sectionHref={resolve('/(app)/scripts')}
		crumbs={crumbsOf(data.folders, script.folderId)}
		name={script.name}
		itemKey={script.key}
		renameLabel="Rename or describe the script"
		onrename={canEdit ? () => (renameOpen = true) : undefined}
	>
		{#snippet badges()}
			<Badge tone="neutral">{language}</Badge>
			{#if script.archived}
				<Badge tone="neutral">Archived</Badge>
			{:else if script.currentVersion}
				<Badge tone="success">Version {script.currentVersion} published</Badge>
			{:else}
				<Badge tone="warning">Not published</Badge>
			{/if}
			{#if script.currentVersion && script.draftChanged && !unsaved}
				<Badge tone="warning">Draft not published</Badge>
			{/if}
		{/snippet}
		{#snippet actions()}
			<div
				class="flex overflow-hidden rounded-control border border-border-strong"
				role="tablist"
				aria-label="Editor"
			>
				{#each [{ value: 'source', label: 'Source' }, { value: 'parameters', label: 'Parameters' }, { value: 'secrets', label: 'Secrets' }] as const as option (option.value)}
					<button
						type="button"
						role="tab"
						aria-selected={tab === option.value}
						disabled={!!data.old}
						class="px-3 py-1.5 text-[12.5px] font-semibold disabled:opacity-45 {tab === option.value
							? 'bg-fg text-surface'
							: 'text-fg-muted hover:text-fg'}"
						onclick={() => (tab = option.value)}
					>
						{option.label}
					</button>
				{/each}
			</div>
			<TagsButton
				tags={data.tagging.tags}
				allTags={data.tagging.allTags}
				canEdit={canManage}
				canManageTags={data.user.grantedPermissions.includes('tag:manage')}
				noun="script"
			/>
			<Button variant="secondary" size="sm" onclick={() => (versionsOpen = true)}>
				<History size={15} /> Versions
			</Button>
			<DraftBar
				currentVersion={script.currentVersion}
				draftChanged={script.draftChanged}
				{unsaved}
				{canEdit}
				ondiscard={discard}
				draftForm="draft-form"
				what="Script steps run version {(script.currentVersion ?? 0) + 1} from then on."
				blocked={previewSchema === undefined
					? 'Fix the parameters first'
					: slotProblem
						? 'Fix the secrets first'
						: undefined}
				badges={false}
			/>
		{/snippet}
		{#snippet menu(close: () => void)}
			{#if canManage}
				<form
					method="POST"
					action={script.archived ? '?/restore' : '?/archive'}
					use:enhance={() => {
						close();
						return ({ update }) => update({ reset: false });
					}}
				>
					<button type="submit" class={menuButton(script.archived ? 'default' : 'archive')}>
						{#if script.archived}
							<ArchiveRestore size={15} class="text-fg-subtle" /> Restore
						{:else}
							<Archive size={15} /> Archive
						{/if}
					</button>
				</form>
				{#if !script.system}
					<button
						type="button"
						class={menuButton('delete')}
						onclick={() => {
							close();
							deleteOpen = true;
						}}
					>
						<Trash2 size={15} /> Delete…
					</button>
				{/if}
			{:else}
				<p class="px-2 py-1.5 text-[13px] text-fg-muted">Nothing more here.</p>
			{/if}
		{/snippet}
	</EditorHeader>

	<div
		class="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[minmax(0,1fr)_24rem] lg:grid-rows-[minmax(0,1fr)]"
	>
		<div class="flex min-h-[28rem] min-w-0 flex-col bg-surface lg:min-h-0">
			{#if data.old}
				<div
					class="flex flex-wrap items-center gap-3 border-b border-warning/40 bg-warning/10 px-4 py-2 text-[13px] text-fg"
					role="status"
				>
					<span class="font-semibold">Version {data.old.version} (read-only)</span>
					<a href={draftHref} class="font-semibold text-accent hover:underline">
						Back to the Draft
					</a>
				</div>
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						label="Version {data.old.version} source"
						language={editorLanguage(script.language)}
						value={data.old.source}
						lines={28}
						fill
						readonly
					/>
				</div>
			{:else if tab === 'source'}
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						id="source"
						label="Script source"
						language={editorLanguage(script.language)}
						lines={28}
						fill
						readonly={!canEdit}
						words={scriptWords(script.language, previewSchema)}
						bind:value={source}
					/>
				</div>
			{:else if tab === 'secrets'}
				<div class="flex min-h-[24rem] flex-1 flex-col gap-4 overflow-y-auto p-5 lg:min-h-0">
					<div class="max-w-2xl text-[13.5px] text-fg-muted">
						<h2 class="text-[15px] font-bold text-fg">Secrets</h2>
						<p class="mt-1">
							Secrets a run on Huxley Agent devices fills from the vault, such as an admin password
							or an API key. Each device gets the values encrypted to its own key; the script reads
							them from the JSON file named in <code class="font-mono">HUXLEY_SECRETS</code>, and
							they're hidden in its output. Approving a version approves these names, so adding one
							needs a new approval.
						</p>
						<p class="mt-1">
							A secret can be limited to some vault items: runs can then only fill it from those,
							and each device checks this too. Changing the list also needs a new approval.
						</p>
						<p class="mt-1">
							A secret can also be bound per client: each client's devices then get the vault item
							that client's binding names. Approvers (the client's own, too) sign each binding apart
							from versions, so adding a client doesn't need a new version.
						</p>
					</div>
					{#if secrets.length === 0}
						<p class="text-[13.5px] text-fg-subtle">This script asks for no secrets.</p>
					{/if}
					<ul class="flex max-w-2xl flex-col gap-2" aria-label="Secrets">
						{#each secrets as slot, i (i)}
							<li class="flex flex-wrap items-end gap-2">
								<label class="flex flex-col gap-1 text-[12.5px] font-semibold text-fg-muted">
									Name
									<input
										class="w-48 rounded-control border border-border-strong bg-surface px-2 py-1.5 font-mono text-[13px] text-fg"
										bind:value={slot.name}
										readonly={!canEdit}
										placeholder="api_key"
										aria-label="Secret {i + 1} name"
									/>
								</label>
								<label
									class="flex min-w-48 flex-1 flex-col gap-1 text-[12.5px] font-semibold text-fg-muted"
								>
									Description
									<input
										class="rounded-control border border-border-strong bg-surface px-2 py-1.5 text-[13px] text-fg"
										bind:value={slot.description}
										readonly={!canEdit}
										placeholder="What to fill it with"
										aria-label="Secret {i + 1} description"
									/>
								</label>
								{#if canEdit}
									<Button
										variant="ghost"
										size="sm"
										aria-label="Remove secret {slot.name || i + 1}"
										onclick={() => secrets.splice(i, 1)}
									>
										<X size={15} />
									</Button>
								{/if}
								<label class="flex w-full items-start gap-2 text-[12.5px] text-fg-muted">
									<input
										type="checkbox"
										class="mt-0.5"
										bind:checked={slot.bound}
										disabled={!canEdit}
										aria-label="Bind secret {i + 1} per client"
									/>
									<span>
										<span class="font-semibold">Bind per client</span>: each client's devices get
										the item that client's signed binding names{slot.allowedItems?.length
											? '; clients without one take an allowed item'
											: ''}.
									</span>
								</label>
								<div
									class="flex w-full flex-col gap-1 text-[12.5px]"
									role="group"
									aria-label="Allowed items for secret {i + 1}"
								>
									<span class="font-semibold text-fg-muted">Allowed items</span>
									{#if slot.allowedItems?.length}
										<ul class="flex flex-wrap gap-1.5">
											{#each slot.allowedItems as id (id)}
												<li
													class="flex items-center gap-1 rounded-control border border-border bg-surface-sunken py-0.5 pr-1 pl-2 text-[12.5px] text-fg"
												>
													{itemLabel(id)}
													{#if canEdit}
														<button
															type="button"
															class="rounded p-0.5 text-fg-subtle hover:text-fg"
															aria-label="Remove {itemLabel(id)}"
															onclick={() => disallow(slot, id)}
														>
															<X size={13} />
														</button>
													{/if}
												</li>
											{/each}
										</ul>
									{:else}
										<p class="text-fg-subtle">Any vault item the run may use.</p>
									{/if}
									{#if canEdit && (slot.allowedItems?.length ?? 0) < MAX_ALLOWED}
										{@const choices = data.vaultItems.filter(
											(v) => !slot.allowedItems?.includes(v.id)
										)}
										{#if choices.length}
											<select
												class="w-full max-w-md rounded-control border border-border-strong bg-surface px-2 py-1.5 text-[13px] text-fg"
												aria-label="Allow a vault item for secret {i + 1}"
												value=""
												onchange={(e) => {
													allow(slot, e.currentTarget.value);
													e.currentTarget.value = '';
												}}
											>
												<option value="">Allow a vault item…</option>
												{#each choices as item (item.id)}
													<option value={item.id}>{item.name} · {item.orgName}</option>
												{/each}
											</select>
										{:else if data.vaultItems.length === 0}
											<p class="text-fg-subtle">No vault items with a secret that you can see.</p>
										{/if}
									{/if}
								</div>
							</li>
						{/each}
					</ul>
					{#if slotProblem}
						<p class="text-[13px] text-danger" role="alert">{slotProblem}</p>
					{/if}
					{#if canEdit && secrets.length < 8}
						<div>
							<Button
								variant="secondary"
								size="sm"
								onclick={() => secrets.push({ name: '', description: '' })}
							>
								<Plus size={15} /> Add Secret
							</Button>
						</div>
					{/if}
				</div>
			{:else}
				<div class="min-h-[24rem] flex-1 p-3 lg:min-h-0">
					<CodeEditor
						id="parameters"
						label="Parameters (JSON Schema)"
						language="json"
						lines={28}
						fill
						readonly={!canEdit}
						lint={lintParameters}
						bind:value={parametersText}
					/>
				</div>
			{/if}
		</div>
		<aside
			class="flex min-h-0 flex-col overflow-y-auto border-t border-border bg-surface px-[18px] pt-4 pb-5 lg:border-t-0 lg:border-l"
			aria-label="Side panel"
		>
			<div class="flex flex-col gap-5">
				<div>
					<p class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">Script</p>
					<h2 class="text-[17px] font-extrabold tracking-tight text-fg">Overview</h2>
					<p class="mt-0.5 text-[12.5px] text-fg-muted">
						The draft: saving keeps it as a draft; publishing makes it the version script steps run.
					</p>
				</div>

				{#if previewSchema === undefined}
					<p
						class="flex items-start gap-2 rounded-card bg-warning/10 px-3 py-2.5 text-[13px] text-fg"
						role="status"
					>
						<TriangleAlert size={15} class="mt-0.5 shrink-0 text-warning" />
						<span>
							The parameters aren't valid JSON.
							<button
								type="button"
								class="font-semibold underline underline-offset-2"
								onclick={() => (tab = 'parameters')}
							>
								Fix Them
							</button>
						</span>
					</p>
				{/if}

				<section class="flex flex-col gap-2">
					{@render sectionTitle('About')}
					{#if script.description}
						<p class="text-[13.5px] text-fg-muted">{script.description}</p>
					{:else if canEdit}
						<p class="text-[13.5px] text-fg-subtle">No description.</p>
					{/if}
					{#if canEdit}
						<div>
							<button
								type="button"
								class="text-[13px] font-semibold text-accent hover:underline"
								onclick={() => (renameOpen = true)}
							>
								Edit Name and Description
							</button>
						</div>
					{/if}
					<dl class="grid grid-cols-[6rem_minmax(0,1fr)] gap-y-1.5 text-[13.5px]">
						<dt class="text-fg-subtle">Language</dt>
						<dd class="text-fg">{language}</dd>
						{#if data.versions[0]?.pack}
							<dt class="text-fg-subtle">From</dt>
							<dd class="text-fg">{fromPack(data.versions[0].pack)}</dd>
						{/if}
					</dl>
				</section>

				<section class="flex flex-col gap-2" aria-label="Parameters">
					{@render sectionTitle('What a Step Asks For')}
					{#if previewSchema === undefined}
						<p class="text-sm text-fg-muted">Not valid JSON yet.</p>
					{:else}
						<FormRenderer schema={previewSchema} bind:values={preview} idPrefix="param" />
					{/if}
					{#if tab === 'source' && !data.old}
						<div>
							<button
								type="button"
								class="text-[13px] font-semibold text-accent hover:underline"
								onclick={() => (tab = 'parameters')}
							>
								Edit the Parameters
							</button>
						</div>
					{/if}
				</section>

				{#if script.draft.secrets?.length && !data.old}
					<section class="flex flex-col gap-1.5 text-[13px]" aria-label="Secrets summary">
						{@render sectionTitle('Secrets')}
						<p class="text-fg-muted">
							A run on devices fills
							<span class="font-mono text-fg">
								{script.draft.secrets.map((s) => s.name).join(', ')}
							</span> from the vault.
						</p>
						{#each script.draft.secrets.filter((s) => s.allowedItems?.length) as slot (slot.name)}
							<p class="text-fg-muted">
								<span class="font-mono text-fg">{slot.name}</span> only from
								{(slot.allowedItems ?? []).map(itemLabel).join(', ')}.
							</p>
						{/each}
						{#each script.draft.secrets.filter((s) => s.bound) as slot (slot.name)}
							<p class="text-fg-muted">
								<span class="font-mono text-fg">{slot.name}</span> is bound per client.
							</p>
						{/each}
					</section>
				{/if}

				{#if data.agentApprovals}
					<ScriptApprovals
						state={data.agentApprovals}
						scriptId={script.id}
						userId={data.user.id}
						canApprove={data.user.grantedPermissions.includes('agent:approve')}
						vaultItems={data.vaultItems}
					/>
				{/if}
				{#if data.agentBindings && data.agentApprovals}
					<SecretBindings
						bindings={data.agentBindings.list}
						scripts={[{ id: script.id, name: script.name, slots: data.agentBindings.slots }]}
						orgs={data.agentBindings.orgs}
						vaultItems={data.vaultItems}
						providerOrgId={data.agentApprovals.statement.providerOrgId}
						canApprove={data.user.grantedPermissions.includes('agent:approve')}
						myApproverId={data.agentApprovals.me?.id ?? null}
					/>
				{/if}
				{#if data.agentRun && data.agentApprovals}
					<RunOnDevices
						version={data.agentRun.version}
						parameters={data.agentRun.parameters}
						secrets={data.agentRun.secrets}
						vaultItems={data.agentRun.vaultItems}
						providerOrgId={data.agentRun.providerOrgId}
						devices={data.agentRun.devices}
						runs={data.agentRun.runs}
						approved={data.agentApprovals.approvals.filter((a) => !a.revoked).length >=
							data.agentApprovals.required}
					/>
				{/if}

				<section class="flex flex-col gap-1.5 text-[13px]">
					{@render sectionTitle('In Workflows')}
					<p class="text-fg-muted">A Run script step runs the published version:</p>
					<code class="rounded bg-surface-sunken px-2 py-1 font-mono text-xs break-all text-fg">
						{`{ type: script, script: ${script.key}, with: { … } }`}
					</code>
				</section>
			</div>
		</aside>
	</div>
</div>

{#snippet sectionTitle(text: string)}
	<h3 class="text-[11px] font-bold tracking-[0.07em] text-fg-subtle uppercase">{text}</h3>
{/snippet}

<VersionsDrawer
	bind:open={versionsOpen}
	name={script.name}
	versions={data.versions}
	currentVersion={script.currentVersion}
	hrefOf={(version) => `${draftHref}?version=${version}`}
/>

<RenameDialog bind:open={renameOpen} name={script.name} description={script.description} />

<DeleteItemDialog bind:open={deleteOpen} noun="script" id={script.id} name={script.name} />

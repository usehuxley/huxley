<!--
	An organization's workflow variables: what it sees (its own and inherited
	ones), and, with variable:manage, setting, editing and removing its own.
	The page's actions come from `variableActions` (#lib/server/variables.ts).
-->
<script lang="ts">
	import { enhance, type SubmitFunction } from '$app/forms';
	import type { components } from '@usehuxley/api-client';
	import { Badge, Button, Field, Input, Select } from '@usehuxley/ui';
	import AiModelInput from '#lib/ai/AiModelInput.svelte';
	import { aiModel } from '#lib/variables/model.ts';

	type Variable = components['schemas']['ResolvedVariable'];

	let {
		variables,
		orgId,
		canManage,
		notify,
		query = ''
	}: {
		variables: Variable[];
		orgId: string;
		canManage: boolean;
		notify: SubmitFunction;
		/** The page's own query (e.g. `org=…`), kept when a form posts so the page reloads the same view. */
		query?: string;
	} = $props();

	const action = (name: string) => (query ? `?${query}&/${name}` : `?/${name}`);

	const types = [
		{ value: 'string', label: 'Text' },
		{ value: 'secret', label: 'Secret' },
		{ value: 'number', label: 'Number' },
		{ value: 'bool', label: 'True/false' },
		{ value: 'json', label: 'JSON' },
		{ value: 'ai_model', label: 'AI Model' }
	];

	// The form: a new variable, or one being edited.
	let editing: string | null = $state(null);
	let key = $state('');
	let kind: string = $state('string');
	let value = $state('');
	// An AI Model variable's stored choice, for the picker to start from.
	let choice: unknown = $state(undefined);
	let description = $state('');
	let locked = $state(false);

	let search = $state('');
	let needle = $derived(search.trim().toLowerCase());
	let shownVariables = $derived(
		needle
			? variables.filter((v) =>
					[v.key, v.description ?? ''].some((t) => t.toLowerCase().includes(needle))
				)
			: variables
	);

	function origin(v: Variable): string {
		if (v.lockedBy) return `Locked by ${v.lockedBy.name}`;
		if (v.source.id === orgId) return v.lockedHere ? 'Set here and locked below' : 'Set here';
		return `Inherited from ${v.source.name}`;
	}
	function text(v: Variable): string {
		if (v.type === 'secret') return '';
		if (v.type === 'json') return JSON.stringify(v.value, null, 2);
		if (v.type === 'ai_model') return JSON.stringify(v.value);
		return typeof v.value === 'string' ? v.value : JSON.stringify(v.value);
	}
	function shown(v: Variable): string {
		if (v.type === 'secret') return '••••••••';
		if (v.type === 'json') return JSON.stringify(v.value);
		if (v.type === 'ai_model') return aiModel(v.value);
		return text(v);
	}
	function usage(v: Variable): string {
		return v.type === 'secret' ? `{{ secrets.${v.key} }}` : `{{ vars.${v.key} }}`;
	}
	/** Fills the form from a variable: to change it here, or to override an inherited one. */
	function edit(v: Variable) {
		editing = v.key;
		key = v.key;
		kind = v.type;
		value = text(v);
		choice = v.type === 'ai_model' ? v.value : undefined;
		description = v.description ?? '';
		locked = v.setHere && v.lockedHere;
		const field = document.getElementById('variable-value');
		field?.scrollIntoView({ block: 'center' });
		field?.focus();
	}
	function reset() {
		editing = null;
		key = '';
		kind = 'string';
		value = '';
		choice = undefined;
		description = '';
		locked = false;
	}
	const saved: SubmitFunction = async (input) => {
		const after = await notify(input);
		return async (opts) => {
			if (after) await after(opts);
			else await opts.update({ reset: false });
			if (opts.result.type === 'success') reset();
		};
	};
</script>

<div class="flex flex-col gap-4">
	{#if variables.length > 8}
		<div class="w-64">
			<Field label="Search variables" for="variable-search">
				<Input id="variable-search" type="search" bind:value={search} />
			</Field>
		</div>
	{/if}
	{#if variables.length === 0}
		<p class="text-sm text-fg-muted">No variables yet.</p>
	{:else if shownVariables.length === 0}
		<p class="text-sm text-fg-muted">No variable matches.</p>
	{:else}
		<ul class="flex flex-col divide-y divide-border" aria-label="Variables">
			{#each shownVariables as v (v.key)}
				<li class="flex flex-wrap items-center justify-between gap-3 py-3 first:pt-0 last:pb-0">
					<div class="min-w-0">
						<p class="flex flex-wrap items-center gap-2 text-sm font-medium text-fg">
							{v.key}
							{#if v.type === 'secret'}<Badge tone="warning">Secret</Badge>{/if}
							{#if v.lockedHere || v.lockedBy}<Badge tone="neutral">Locked</Badge>{/if}
						</p>
						{#if v.description}<p class="mt-0.5 text-xs text-fg">{v.description}</p>{/if}
						<p class="mt-0.5 font-mono text-xs break-all text-fg-muted">{shown(v)}</p>
						<p class="mt-0.5 text-xs text-fg-muted">{origin(v)} · <code>{usage(v)}</code></p>
					</div>
					{#if canManage && !v.lockedBy}
						<div class="flex items-center gap-1">
							<Button
								variant="ghost"
								size="sm"
								aria-label="{v.setHere ? 'Edit' : 'Override'} {v.key}"
								onclick={() => edit(v)}
							>
								{v.setHere ? 'Edit' : 'Override'}
							</Button>
							{#if v.setHere}
								<form method="POST" action={action('clearVariable')} use:enhance={notify}>
									<input type="hidden" name="orgId" value={orgId} />
									<input type="hidden" name="key" value={v.key} />
									<Button type="submit" variant="ghost" size="sm" aria-label="Remove {v.key}">
										Remove
									</Button>
								</form>
							{/if}
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	{/if}

	{#if canManage}
		<form
			method="POST"
			action={action('variable')}
			class="flex flex-col gap-3 border-t border-border pt-4"
			use:enhance={saved}
		>
			<p class="text-sm font-medium text-fg">
				{editing ? `Change ${editing}` : 'Add a variable'}
			</p>
			<input type="hidden" name="orgId" value={orgId} />
			<div class="flex flex-wrap items-end gap-3">
				<Field label="Variable" for="variable-key">
					<Input
						id="variable-key"
						name="key"
						required
						pattern="[a-z][a-z0-9_]*"
						maxlength={64}
						placeholder="m365_domain"
						readonly={editing !== null}
						bind:value={key}
					/>
				</Field>
				<Field label="Type" for="variable-type">
					<Select id="variable-type" name="type" options={types} bind:value={kind} />
				</Field>
				<div class="min-w-64 flex-1">
					<Field
						label="Value"
						for="variable-value"
						hint={editing && kind === 'secret'
							? 'Secrets are never shown: enter it again.'
							: undefined}
					>
						{#if kind === 'json'}
							<textarea
								id="variable-value"
								name="value"
								rows="3"
								required
								class="w-full rounded-control border border-border bg-bg px-2.5 py-1.5 font-mono text-sm text-fg"
								bind:value></textarea>
						{:else if kind === 'ai_model'}
							{#key editing}
								<AiModelInput {orgId} name="value" value={choice} id="variable-value" />
							{/key}
						{:else}
							<Input
								id="variable-value"
								name="value"
								type={kind === 'secret' ? 'password' : 'text'}
								autocomplete="off"
								required
								bind:value
							/>
						{/if}
					</Field>
				</div>
			</div>
			<div class="flex flex-wrap items-end gap-3">
				<div class="min-w-64 flex-1">
					<Field label="Description" for="variable-description" hint="Optional: what it's for">
						<Input
							id="variable-description"
							name="description"
							maxlength={500}
							bind:value={description}
						/>
					</Field>
				</div>
				<label class="flex items-center gap-2 pb-2 text-sm text-fg">
					<input type="checkbox" name="locked" bind:checked={locked} /> Lock below
				</label>
				<Button type="submit">{editing ? 'Save' : 'Set'}</Button>
				{#if editing}
					<Button variant="ghost" onclick={reset}>Cancel</Button>
				{/if}
			</div>
		</form>
	{/if}
</div>

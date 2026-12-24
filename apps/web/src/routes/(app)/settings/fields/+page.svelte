<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Plus } from '@lucide/svelte';
	import { Badge, Button, Card, Dialog, Field, Input, Select, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let fieldType = $state('text');
	let creating = $state(false);
	let createError = $state('');
	let orgName = (id: string | null | undefined) => data.orgs.find((o) => o.id === id)?.name;

	const types = [
		{ value: 'text', label: 'Text' },
		{ value: 'long_text', label: 'Long text' },
		{ value: 'number', label: 'Number' },
		{ value: 'boolean', label: 'Yes / no' },
		{ value: 'date', label: 'Date' },
		{ value: 'select', label: 'Choice' },
		{ value: 'multi_select', label: 'Multiple choice' },
		{ value: 'url', label: 'Web address' },
		{ value: 'email', label: 'Email address' }
	];
	const typeLabel = (t: string) => types.find((x) => x.value === t)?.label ?? t;

	function startCreate() {
		createError = '';
		fieldType = 'text';
		creating = true;
	}

	/** Creating: errors stay in the dialog; on success it closes. */
	const created: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: 'Field added.', tone: 'success' });
				creating = false;
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				createError = failed?.message ?? 'Something went wrong.';
			}
		};

	const notify: SubmitFunction = () => {
		return async ({ result, update }) => {
			await update();
			if (result.type === 'success' || result.type === 'failure') {
				toast.push({
					title: String(result.data?.message ?? 'Done'),
					tone: result.type === 'success' ? 'success' : 'danger'
				});
			}
		};
	};
</script>

<PageTitle title="Fields · Settings" />

<div class="flex flex-col gap-6">
	<Card title="Organization Fields" description="Extra details you track for each organization.">
		{#snippet actions()}
			<Button onclick={startCreate}><Plus size={16} /> New Field</Button>
		{/snippet}
		{#if data.fields.length === 0}
			<p class="text-sm text-fg-muted">No custom fields yet.</p>
		{:else}
			<ul class="flex flex-col divide-y divide-border">
				{#each data.fields as field (field.id)}
					<li class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0">
						<div class="min-w-0">
							<p class="flex items-center gap-2 text-sm font-medium text-fg">
								<span class={field.archivedAt ? 'line-through opacity-60' : ''}>{field.label}</span>
								<code class="font-mono text-xs text-fg-muted">{field.key}</code>
								{#if field.required}<Badge tone="warning">Required</Badge>{/if}
								{#if field.archivedAt}<Badge>Archived</Badge>{/if}
							</p>
							<p class="mt-0.5 text-sm text-fg-muted">
								{typeLabel(field.fieldType)}{field.scopeOrgId
									? ` · Only ${orgName(field.scopeOrgId) ?? 'one organization'} and below`
									: ''}
							</p>
						</div>
						<form method="POST" action="?/archiveField" use:enhance={notify}>
							<input type="hidden" name="id" value={field.id} />
							<input type="hidden" name="archived" value={String(!field.archivedAt)} />
							<Button
								type="submit"
								size="sm"
								aria-label="{field.archivedAt ? 'Restore' : 'Archive'} {field.label}"
							>
								{field.archivedAt ? 'Restore' : 'Archive'}
							</Button>
						</form>
					</li>
				{/each}
			</ul>
		{/if}
	</Card>
</div>

<Dialog
	bind:open={creating}
	title="New Field"
	description="A field every organization has, or only one client's part of the tree."
>
	<form method="POST" action="?/createField" class="flex flex-col gap-4" use:enhance={created}>
		{#if createError}
			<p role="alert" class="text-sm text-danger">{createError}</p>
		{/if}
		<Field label="Field label" for="fieldLabel">
			<Input
				id="fieldLabel"
				name="label"
				required
				maxlength={100}
				placeholder="e.g. Contract renewal"
			/>
		</Field>
		<Field label="Type" for="fieldType">
			<Select id="fieldType" name="fieldType" bind:value={fieldType} options={types} />
		</Field>
		{#if fieldType === 'select' || fieldType === 'multi_select'}
			<Field label="Options" for="fieldOptions" hint="One per line.">
				<textarea
					id="fieldOptions"
					name="options"
					rows="3"
					required
					class="w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg"
				></textarea>
			</Field>
		{/if}
		<Field label="Help text" for="fieldHelp">
			<Input id="fieldHelp" name="help" maxlength={500} />
		</Field>
		<Field label="Only for" for="scopeOrgId" hint="Leave empty to apply to every organization.">
			<Select
				id="scopeOrgId"
				name="scopeOrgId"
				options={[
					{ value: '', label: 'Every organization' },
					...data.orgs.map((o) => ({ value: o.id, label: o.name }))
				]}
			/>
		</Field>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" name="required" /> Required
		</label>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (creating = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Add Field</Button>
		</div>
	</form>
</Dialog>

<!--
	The side panel for the field selected on the form designer's canvas:
	what it asks, its type, the name workflows read it by, its choices and
	when it's shown.
-->
<script lang="ts">
	import { Plus, Trash2, X } from '@lucide/svelte';
	import { Button, Field, Input, Select, type FieldKind } from '@usehuxley/ui';
	import SidePanel from '#lib/workflows/editor/SidePanel.svelte';
	import { KINDS, hasOptions, nameFrom, type BuilderField } from '#lib/form-renderer/builder.ts';
	import { kindInfo } from './kinds.ts';

	let {
		fields = $bindable(),
		index,
		problem,
		readonly = false,
		onclose,
		onremove
	}: {
		fields: BuilderField[];
		index: number;
		problem?: string;
		readonly?: boolean;
		onclose: () => void;
		onremove: () => void;
	} = $props();

	let field = $derived(fields[index]);
	let info = $derived(kindInfo(field.kind));
	const id = (what: string) => `field-${what}`;

	// A label typed into a new field names it, until the name is edited.
	function labelled(label: string) {
		const generated = /^field(_\d+)?$/.test(field.name);
		fields[index].label = label;
		if (generated && label.trim()) {
			fields[index].name = nameFrom(
				label,
				fields.filter((_, k) => k !== index).map((f) => f.name)
			);
		}
	}

	function setKind(kind: FieldKind) {
		const f = fields[index];
		f.kind = kind;
		if (hasOptions(kind) && !f.lookup && !f.options.some((o) => o.trim())) {
			f.options = ['Option 1', 'Option 2'];
		}
	}

	let others = $derived(
		fields
			.map((f, k) => ({ f, k }))
			.filter(({ k }) => k !== index)
			.map(({ f }) => ({ value: f.name, label: f.label.trim() || f.name }))
	);
	let target = $derived(fields.find((f) => f.name === field.showIf?.field));
</script>

<SidePanel
	icon={info.icon}
	kicker={info.label}
	title={field.label.trim() || field.name}
	description="What people answer, and how workflows read it."
	label="Field settings"
	{onclose}
>
	{#if problem}
		<p class="rounded-card bg-warning/10 px-3 py-2 text-[13px] text-fg" role="alert">{problem}</p>
	{/if}
	<fieldset class="flex flex-col gap-3" disabled={readonly}>
		<Field label="Label" for={id('label')} hint="The question, as people see it.">
			<Input
				id={id('label')}
				value={field.label}
				placeholder="e.g. Start date"
				oninput={(e: Event & { currentTarget: HTMLInputElement }) =>
					labelled(e.currentTarget.value)}
			/>
		</Field>
		<Field label="Type" for={id('type')}>
			<Select
				id={id('type')}
				value={field.kind}
				options={KINDS}
				onchange={(e: Event & { currentTarget: HTMLSelectElement }) =>
					setKind(e.currentTarget.value as FieldKind)}
			/>
		</Field>
		<Field
			label="Name in workflows"
			for={id('name')}
			hint="Workflows read the answer as trigger.answers.{field.name || '…'}."
		>
			<Input
				id={id('name')}
				class="font-mono"
				spellcheck="false"
				autocomplete="off"
				bind:value={fields[index].name}
			/>
		</Field>
		<label class="flex items-center gap-2 text-sm text-fg">
			<input type="checkbox" bind:checked={fields[index].required} />
			Required
		</label>
		<Field label="Help" for={id('help')} hint="Shown under it.">
			<Input id={id('help')} bind:value={fields[index].help} />
		</Field>
		{#if !hasOptions(field.kind) && field.kind !== 'boolean'}
			<Field label="Placeholder" for={id('placeholder')} hint="Shown in it until it's filled in.">
				<Input id={id('placeholder')} bind:value={fields[index].placeholder} />
			</Field>
		{/if}
	</fieldset>

	{#if hasOptions(field.kind)}
		<section class="flex flex-col gap-2 border-t border-border pt-4" aria-label="Choices">
			<h3 class="text-sm font-semibold text-fg">Choices</h3>
			<label class="flex items-center gap-2 text-sm text-fg">
				<input
					type="checkbox"
					disabled={readonly}
					checked={field.lookup !== null}
					onchange={(e) =>
						(fields[index].lookup = e.currentTarget.checked
							? { action: '', connection: '', items: '', value: '', label: '', extra: {} }
							: null)}
				/>
				From an integration
			</label>
			{#if fields[index].lookup}
				{@const lookup = fields[index].lookup}
				<fieldset class="flex flex-col gap-3" disabled={readonly}>
					<Field label="Action (read-only)" for={id('lookup-action')}>
						<Input
							id={id('lookup-action')}
							class="font-mono"
							placeholder="msgraph/listUsers"
							spellcheck="false"
							bind:value={lookup.action}
						/>
					</Field>
					<Field label="Connection" for={id('lookup-connection')} hint="Optional">
						<Input id={id('lookup-connection')} class="font-mono" bind:value={lookup.connection} />
					</Field>
					<Field label="List in the response" for={id('lookup-items')}>
						<Input
							id={id('lookup-items')}
							class="font-mono"
							placeholder="value"
							bind:value={lookup.items}
						/>
					</Field>
					<div class="grid grid-cols-2 gap-2">
						<Field label="Value of each" for={id('lookup-value')}>
							<Input
								id={id('lookup-value')}
								class="font-mono"
								placeholder="id"
								bind:value={lookup.value}
							/>
						</Field>
						<Field label="Label of each" for={id('lookup-label')}>
							<Input
								id={id('lookup-label')}
								class="font-mono"
								placeholder="displayName"
								bind:value={lookup.label}
							/>
						</Field>
					</div>
				</fieldset>
			{:else}
				<ul class="flex flex-col gap-1.5">
					{#each fields[index].options as option, k (k)}
						<li class="flex items-center gap-1.5">
							<Input
								aria-label="Choice {k + 1}"
								title={option}
								class="h-8"
								disabled={readonly}
								bind:value={fields[index].options[k]}
							/>
							{#if !readonly}
								<button
									type="button"
									class="grid size-8 shrink-0 place-items-center rounded-control text-fg-muted hover:bg-surface-sunken hover:text-danger"
									aria-label="Remove choice {k + 1}"
									onclick={() => fields[index].options.splice(k, 1)}
								>
									<X size={14} />
								</button>
							{/if}
						</li>
					{/each}
				</ul>
				{#if !readonly}
					<div>
						<Button
							type="button"
							size="sm"
							variant="ghost"
							onclick={() => fields[index].options.push('')}
						>
							<Plus size={14} /> Add a choice
						</Button>
					</div>
				{/if}
			{/if}
		</section>
	{/if}

	<section class="flex flex-col gap-3 border-t border-border pt-4" aria-label="When it's shown">
		<h3 class="text-sm font-semibold text-fg">When it's shown</h3>
		<Field label="Show only when" for={id('show-if')}>
			<Select
				id={id('show-if')}
				disabled={readonly}
				value={field.showIf?.field ?? ''}
				options={[{ value: '', label: 'Always shown' }, ...others]}
				onchange={(e: Event & { currentTarget: HTMLSelectElement }) => {
					const name = e.currentTarget.value;
					fields[index].showIf = name
						? { field: name, values: fields[index].showIf?.values ?? '' }
						: null;
				}}
			/>
		</Field>
		{#if fields[index].showIf}
			{@const rule = fields[index].showIf}
			<Field
				label="…is"
				for={id('show-if-values')}
				hint={target?.kind === 'boolean'
					? 'true or false. Empty: answered at all.'
					: 'One answer, or several separated by commas. Empty: answered at all.'}
			>
				<Input id={id('show-if-values')} disabled={readonly} bind:value={rule.values} />
			</Field>
		{/if}
	</section>

	{#snippet footer()}
		{#if !readonly}
			<Button type="button" size="sm" variant="ghost" class="text-danger" onclick={onremove}>
				<Trash2 size={14} /> Remove this field
			</Button>
		{/if}
	{/snippet}
</SidePanel>

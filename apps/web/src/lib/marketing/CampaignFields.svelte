<script lang="ts">
	import { CurrencySelect, Field, Input, MoneyInput, Select } from '@usehuxley/ui';
	import { CAMPAIGN_KINDS, CAMPAIGN_STATUSES } from './labels.ts';

	type SelectOption = { value: string; label: string };

	/** A campaign's editable fields, for creating and changing one. */
	type Values = {
		name?: string;
		kind?: string;
		status?: string;
		startsOn?: string | null;
		endsOn?: string | null;
		ownerId?: string | null;
		description?: string;
		budget?: string;
		actualCost?: string;
		expectedRevenue?: string;
		currency?: string;
	};
	let {
		values = {},
		people = [],
		errors = {}
	}: {
		values?: Values;
		/** Owners to choose from; empty hides the field. */
		people?: SelectOption[];
		errors?: Record<string, string>;
	} = $props();
	// svelte-ignore state_referenced_locally
	let currency = $state(values.currency ?? 'USD');
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<Field label="Name" for="name" error={errors.name}>
	<Input id="name" name="name" required maxlength={200} value={values.name ?? ''} />
</Field>
<div class="grid gap-4 sm:grid-cols-2">
	<Field label="Type" for="kind">
		<Select id="kind" name="kind" value={values.kind ?? 'email'} options={[...CAMPAIGN_KINDS]} />
	</Field>
	<Field label="Status" for="status">
		<Select
			id="status"
			name="status"
			value={values.status ?? 'planned'}
			options={[...CAMPAIGN_STATUSES]}
		/>
	</Field>
</div>
<div class="grid gap-4 sm:grid-cols-2">
	<Field label="Starts" for="startsOn" error={errors.startsOn}>
		<Input id="startsOn" name="startsOn" type="date" value={values.startsOn ?? ''} />
	</Field>
	<Field label="Ends" for="endsOn" error={errors.endsOn}>
		<Input id="endsOn" name="endsOn" type="date" value={values.endsOn ?? ''} />
	</Field>
</div>
<div class="grid gap-4 sm:grid-cols-4">
	<Field label="Budget" for="budget" error={errors.budget}>
		<MoneyInput id="budget" name="budget" {currency} value={values.budget ?? ''} placeholder="0" />
	</Field>
	<Field label="Actual cost" for="actualCost" error={errors.actualCost}>
		<MoneyInput
			id="actualCost"
			name="actualCost"
			{currency}
			value={values.actualCost ?? ''}
			placeholder="0"
		/>
	</Field>
	<Field label="Expected revenue" for="expectedRevenue" error={errors.expectedRevenue}>
		<MoneyInput
			id="expectedRevenue"
			name="expectedRevenue"
			{currency}
			value={values.expectedRevenue ?? ''}
			placeholder="0"
		/>
	</Field>
	<Field label="Currency" for="currency" error={errors.currency}>
		<CurrencySelect id="currency" name="currency" bind:value={currency} />
	</Field>
</div>
{#if people.length > 0}
	<Field label="Owner" for="ownerId">
		<Select
			id="ownerId"
			name="ownerId"
			value={values.ownerId ?? ''}
			options={[{ value: '', label: 'Me' }, ...people]}
		/>
	</Field>
{:else if values.ownerId}
	<input type="hidden" name="ownerId" value={values.ownerId} />
{/if}
<Field label="Description" for="description" error={errors.description}>
	<textarea id="description" name="description" rows="3" maxlength={8000} class={textarea}
		>{values.description ?? ''}</textarea
	>
</Field>

<script lang="ts">
	import { CurrencySelect, Field, Input, MoneyInput, Select } from '@usehuxley/ui';
	import { picklistOptions } from '#lib/picklists/options.ts';
	import { FORECASTS } from './labels.ts';

	type SelectOption = { value: string; label: string };

	/** An opportunity's editable fields, for creating and changing one. */
	type Values = {
		name?: string;
		description?: string;
		amount?: string;
		recurring?: string;
		currency?: string;
		probabilityOverride?: number | null;
		closeDate?: string | null;
		forecast?: string;
		ownerId?: string | null;
		contactId?: string | null;
		source?: string | null;
		campaignId?: string | null;
	};
	let {
		values = {},
		people,
		sources = [],
		contacts = [],
		campaigns = [],
		errors = {},
		stageProbability,
		defaultCurrency = 'USD'
	}: {
		values?: Values;
		people: SelectOption[];
		/** The Lead and Opportunity Sources list (Settings → Sales Pipeline). */
		sources?: { name: string }[];
		contacts?: SelectOption[];
		/** Marketing campaigns to pick as the source; empty keeps the one it has. */
		campaigns?: SelectOption[];
		errors?: Record<string, string>;
		/** The stage's chance of winning, shown as the default. */
		stageProbability?: number;
		/** The org's default currency, preselected and listed first. */
		defaultCurrency?: string;
	} = $props();
	// The money fields follow the picked currency's symbol and decimals.
	// svelte-ignore state_referenced_locally
	let currency = $state(values.currency ?? defaultCurrency);
	const textarea =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<Field label="Name" for="name" error={errors.name}>
	<Input id="name" name="name" required maxlength={200} value={values.name ?? ''} />
</Field>
<div class="grid gap-4 sm:grid-cols-3">
	<Field label="One-time value" for="amount" error={errors.amount}>
		<MoneyInput
			id="amount"
			name="amount"
			{currency}
			value={values.amount ?? ''}
			placeholder="0"
			invalid={!!errors.amount}
		/>
	</Field>
	<Field label="Monthly recurring" for="recurring" error={errors.recurring}>
		<MoneyInput
			id="recurring"
			name="recurring"
			{currency}
			value={values.recurring ?? ''}
			placeholder="0"
			invalid={!!errors.recurring}
		/>
	</Field>
	<Field label="Currency" for="currency" error={errors.currency}>
		<CurrencySelect
			id="currency"
			name="currency"
			bind:value={currency}
			preferred={defaultCurrency}
		/>
	</Field>
</div>
<div class="grid gap-4 sm:grid-cols-3">
	<Field label="Expected close" for="closeDate" error={errors.closeDate}>
		<Input id="closeDate" name="closeDate" type="date" value={values.closeDate ?? ''} />
	</Field>
	<Field
		label="Probability %"
		for="probability"
		error={errors.probability}
		hint={stageProbability != null
			? `Blank uses the stage's ${stageProbability}%`
			: 'Blank uses the stage’s'}
	>
		<Input
			id="probability"
			name="probability"
			type="number"
			min={0}
			max={100}
			value={values.probabilityOverride ?? ''}
		/>
	</Field>
	<Field label="Forecast" for="forecast">
		<Select
			id="forecast"
			name="forecast"
			value={values.forecast ?? 'pipeline'}
			options={FORECASTS.map((f) => ({ value: f.value, label: f.label }))}
		/>
	</Field>
</div>
<div class="grid gap-4 sm:grid-cols-3">
	<Field label="Owner" for="ownerId">
		<Select
			id="ownerId"
			name="ownerId"
			value={values.ownerId ?? ''}
			options={[{ value: '', label: 'Me' }, ...people]}
		/>
	</Field>
	{#if contacts.length > 0}
		<Field label="Contact" for="contactId" error={errors.contactId}>
			<Select
				id="contactId"
				name="contactId"
				value={values.contactId ?? ''}
				options={[{ value: '', label: 'None' }, ...contacts]}
			/>
		</Field>
	{/if}
	<Field label="Source" for="source" error={errors.source}>
		<Select
			id="source"
			name="source"
			value={values.source ?? ''}
			options={picklistOptions(sources, values.source)}
		/>
	</Field>
</div>
{#if campaigns.length > 0}
	<Field label="Campaign" for="campaignId" error={errors.campaignId}>
		<Select
			id="campaignId"
			name="campaignId"
			value={values.campaignId ?? ''}
			options={[{ value: '', label: 'None' }, ...campaigns]}
		/>
	</Field>
{:else if values.campaignId}
	<input type="hidden" name="campaignId" value={values.campaignId} />
{/if}
<Field label="Description" for="description" error={errors.description}>
	<textarea id="description" name="description" rows="4" maxlength={8000} class={textarea}
		>{values.description ?? ''}</textarea
	>
</Field>

<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Button, Card, CurrencySelect, Field, Input, Select, toast } from '@usehuxley/ui';
	import { money } from '#lib/expenses/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();

	const said =
		(): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			const back = result.type === 'success' || result.type === 'failure' ? result.data : undefined;
			const message = (back as { message?: string } | undefined)?.message;
			toast.push({
				title: message ?? 'Done.',
				tone: result.type === 'success' ? 'success' : 'danger'
			});
		};
	const today = () => new Date(Date.now()).toISOString().slice(0, 10);
</script>

<PageTitle title="Mileage Rates · Settings" />

<div class="flex flex-col gap-6">
	<Card
		title="Mileage Rates"
		description="Mileage is the distance times the rate in effect on the day."
	>
		<ul class="flex flex-col divide-y divide-border text-sm" aria-label="Mileage rates">
			{#each data.rates as r (r.id)}
				<li class="flex items-center justify-between gap-3 py-2 first:pt-0">
					<span class="text-fg">
						{money(r.rate, r.currency)} per {r.unit === 'km' ? 'kilometer' : 'mile'}
						<span class="text-fg-muted">from {r.effectiveFrom}</span>
					</span>
					<form method="POST" action="?/deleteRate" use:enhance={said()}>
						<input type="hidden" name="id" value={r.id} />
						<Button
							type="submit"
							size="sm"
							variant="ghost"
							aria-label="Remove the rate from {r.effectiveFrom}"
						>
							Remove
						</Button>
					</form>
				</li>
			{/each}
		</ul>
		<form
			method="POST"
			action="?/setRate"
			class="mt-3 flex flex-wrap items-end gap-2"
			use:enhance={said()}
		>
			<Field label="Rate" for="rate">
				<Input id="rate" name="rate" inputmode="decimal" required class="w-28" />
			</Field>
			<Field label="Per" for="unit">
				<Select
					id="unit"
					name="unit"
					value="mi"
					options={[
						{ value: 'mi', label: 'Mile' },
						{ value: 'km', label: 'Kilometer' }
					]}
				/>
			</Field>
			<Field label="Currency" for="rate-currency">
				<CurrencySelect id="rate-currency" name="currency" preferred={data.defaultCurrency} />
			</Field>
			<Field label="From" for="rate-from">
				<Input id="rate-from" name="effectiveFrom" type="date" value={today()} required />
			</Field>
			<Button type="submit" variant="primary">Set the Rate</Button>
		</form>
	</Card>
</div>

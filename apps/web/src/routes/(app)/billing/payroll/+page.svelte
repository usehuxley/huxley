<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import { Button, Card, Field, Input } from '@usehuxley/ui';

	const today = new Date().toISOString().slice(0, 10);
	let payFrom = $state(`${today.slice(0, 8)}01`);
	let payTo = $state(today);
</script>

<PageTitle title="Payroll Export" />

<div class="flex flex-col gap-5">
	<div>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Payroll Export</h1>
		<p class="mt-1 text-sm text-fg-subtle">
			Approved time and approved time off from timesheets, for your payroll system.
		</p>
	</div>
	<Card title="Payroll Export" description="Approved time and approved time off, as CSV.">
		<div class="flex flex-wrap items-end gap-3">
			<Field label="From" for="pay-from">
				<Input id="pay-from" type="date" bind:value={payFrom} />
			</Field>
			<Field label="To" for="pay-to"><Input id="pay-to" type="date" bind:value={payTo} /></Field>
			<!-- eslint-disable svelte/no-navigation-without-resolve -- resolve() plus a query string -->
			<Button
				href="{resolve('/(app)/billing/payroll')}/payroll.csv?from={payFrom}&to={payTo}"
				download
			>
				Download CSV
			</Button>
			<!-- eslint-enable svelte/no-navigation-without-resolve -->
		</div>
	</Card>
</div>

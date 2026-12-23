<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { resolve } from '$app/paths';
	import type { SubmitFunction } from '$app/forms';
	import { enhance } from '#lib/lists/enhance.ts';
	import { Button, Card, Field, Input, Select, toast } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const saved: SubmitFunction =
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({
					title: (result.data as { done?: string } | undefined)?.done ?? 'Saved.',
					tone: 'success'
				});
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Timesheets · Settings" />

<Card title="Timesheet Periods" description="How periods are cut.">
	<form
		method="POST"
		action="?/settings"
		class="flex flex-wrap items-end gap-3"
		use:enhance={saved}
	>
		<div class="w-44">
			<Field label="Periods" for="ts-period">
				<Select
					id="ts-period"
					name="periodDays"
					value={String(data.settings.periodDays)}
					options={[
						{ value: '7', label: 'Weekly' },
						{ value: '14', label: 'Every two weeks' }
					]}
				/>
			</Field>
		</div>
		<div class="w-48">
			<Field label="A period starts on" for="ts-anchor">
				<Input id="ts-anchor" name="anchor" type="date" value={data.settings.anchor} />
			</Field>
		</div>
		<Button type="submit">Save</Button>
	</form>
	{#if data.user.activeModules.includes('billing')}
		<p class="mt-3 text-sm text-fg-muted">
			Whether only time on approved timesheets is billed is set in
			<a
				href={resolve('/(app)/settings/billing')}
				class="font-semibold text-accent hover:underline"
			>
				Settings → Billing
			</a>.
		</p>
	{/if}
</Card>

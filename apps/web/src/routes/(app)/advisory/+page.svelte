<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { Button } from '@usehuxley/ui';
	import WorkList from '#lib/advisory/WorkList.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let w = $derived(data.work);
</script>

<PageTitle title="Advisor dashboard" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Advisor dashboard
			</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				{data.mine ? 'The clients you advise' : 'Every client you can see'}: reviews coming up,
				what's behind, and what's waiting on clients.
			</p>
		</div>
		<form method="GET" class="ml-auto flex items-center gap-2">
			<label class="flex items-center gap-2 text-sm text-fg">
				<input type="checkbox" name="all" checked={!data.mine} /> Every client
			</label>
			<Button type="submit">Show</Button>
		</form>
	</div>
	<div class="grid gap-5 lg:grid-cols-2">
		<WorkList
			title="Business reviews coming up"
			items={w.upcomingReviews}
			empty="None being prepared."
		/>
		<WorkList
			title="Preparation overdue"
			description="Past their due date, or meeting within two days, still being prepared."
			items={w.overduePreparation}
		/>
		<WorkList
			title="Past their review cadence"
			description="Clients whose tier says a review is overdue, with none being prepared."
			items={w.pastCadence}
		/>
		<WorkList
			title="Alignment reviews overdue"
			description="Standards due for review and no alignment review in a year."
			items={w.staleAlignment}
		/>
		<WorkList
			title="Waiting on clients"
			description="Recommendations proposed two weeks ago or more, still undecided."
			items={w.waitingOnClients}
		/>
		<WorkList title="Action items overdue" items={w.overdueActions} />
	</div>
</div>

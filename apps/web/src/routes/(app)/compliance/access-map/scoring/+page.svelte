<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '#lib/enhance.ts';
	import { resolve } from '$app/paths';
	import { Button, Card, Dialog, Input } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let groups = $derived(
		data.scoring.weights.reduce<Map<string, typeof data.scoring.weights>>(
			(m, w) => m.set(w.group, [...(m.get(w.group) ?? []), w]),
			new Map()
		)
	);
	let resetting = $state(false);
</script>

<PageTitle title="Scoring · Access Map" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/compliance/access-map')} class="text-sm text-fg-muted hover:text-fg">
				← Access Map
			</a>
			<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">
				Scoring Weights
			</h1>
			<p class="mt-1 max-w-3xl text-sm text-fg-subtle">
				The points each factor adds to a node's or an edge's risk score, for every access map on
				this instance. Scores are capped at 100: under 25 is low, under 50 medium, under 75 high,
				else critical. {data.scoring.changed === 0
					? 'These are the defaults.'
					: `${data.scoring.changed} differ from the defaults${data.scoring.updatedByName ? `, last changed by ${data.scoring.updatedByName}` : ''}.`}
			</p>
		</div>
		{#if data.canManage && data.scoring.changed > 0}
			<div class="ml-auto">
				<Button onclick={() => (resetting = true)}>Reset to Defaults</Button>
			</div>
		{/if}
	</div>

	<form method="POST" action="?/save" class="flex flex-col gap-5" use:enhance={toasted()}>
		<fieldset class="contents" disabled={!data.canManage}>
			<div class="grid gap-5 lg:grid-cols-2">
				{#each [...groups] as [group, weights] (group)}
					<Card title={group}>
						<ul class="flex flex-col gap-2 text-sm" aria-label="{group} weights">
							{#each weights as w (w.key)}
								<li class="flex items-center gap-3">
									<label for="w-{w.key}" class="flex-1 text-fg">
										{w.label}
										{#if w.points !== w.default}
											<span class="text-xs text-fg-subtle">(default {w.default})</span>
										{/if}
									</label>
									<Input
										id="w-{w.key}"
										name="w.{w.key}"
										type="number"
										min={0}
										max={100}
										value={String(w.points)}
										class="w-20 text-right tabular-nums"
									/>
								</li>
							{/each}
						</ul>
					</Card>
				{/each}
			</div>
		</fieldset>
		{#if data.canManage}
			<div>
				<Button type="submit" variant="primary">Save</Button>
			</div>
		{:else}
			<p class="text-sm text-fg-subtle">Only compliance admins (grc:manage) change these.</p>
		{/if}
	</form>
</div>

<Dialog bind:open={resetting} title="Reset to the Defaults?">
	<p class="text-sm text-fg-muted">
		Every weight goes back to its default, and every map is rescored.
	</p>
	{#snippet footer()}
		<Button onclick={() => (resetting = false)}>Cancel</Button>
		<form method="POST" action="?/reset" use:enhance={toasted(() => (resetting = false))}>
			<Button type="submit" variant="danger">Reset Them</Button>
		</form>
	{/snippet}
</Dialog>

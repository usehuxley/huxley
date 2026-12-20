<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { PRIORITIES } from '#lib/advisory/labels.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let s = $derived(data.standard);
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 text-sm text-fg';
</script>

<PageTitle title={`${s.question} · Standards`} />

<div class="flex flex-col gap-5">
	<div>
		<a href={resolve('/(app)/advisory/standards')} class="text-sm text-fg-muted hover:text-fg">
			Standards
		</a>
		<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{s.question}</h1>
		<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
			<span class="font-mono">{s.key}</span>
			{#if s.packKey}<span>· from {s.packKey}</span>{/if}
			{#if s.edited}<Badge tone="info">Edited here; reinstalling the pack keeps it</Badge>{/if}
			{#if !s.active}<Badge>Retired</Badge>{/if}
		</p>
	</div>

	<Card>
		<form method="POST" action="?/save" class="grid gap-3 sm:grid-cols-2" use:enhance={toasted()}>
			<fieldset class="contents" disabled={!data.canManage}>
				<Field label="Question" for="q" class="sm:col-span-2">
					<Input id="q" name="question" required maxlength={500} value={s.question} />
				</Field>
				<Field label="Category" for="cat">
					<Input id="cat" name="category" required maxlength={100} value={s.category} />
				</Field>
				<Field label="Priority" for="prio">
					<Select id="prio" name="priority" value={s.priority} options={[...PRIORITIES]} />
				</Field>
				<Field label="Why it matters" for="why" class="sm:col-span-2">
					<textarea id="why" name="why" rows="3" maxlength={4000} class={box}
						>{s.why ?? ''}</textarea
					>
				</Field>
				<Field label="How to check" for="how" class="sm:col-span-2">
					<textarea id="how" name="howToCheck" rows="2" maxlength={4000} class={box}
						>{s.howToCheck ?? ''}</textarea
					>
				</Field>
				<Field label="Usual remedy" for="remedy" class="sm:col-span-2">
					<textarea id="remedy" name="remedy" rows="2" maxlength={4000} class={box}
						>{s.remedy ?? ''}</textarea
					>
				</Field>
				<Field label="Review every (days)" for="interval">
					<Input
						id="interval"
						name="reviewIntervalDays"
						type="number"
						min="30"
						max="1095"
						value={String(s.reviewIntervalDays)}
					/>
				</Field>
				<fieldset>
					<legend class="mb-1 text-sm font-medium text-fg">Only for these tiers</legend>
					{#each data.tiers as t (t.id)}
						<label class="flex items-center gap-2 text-sm text-fg">
							<input
								type="checkbox"
								name="tierIds"
								value={t.id}
								checked={s.tierIds.includes(t.id)}
							/>
							{t.name}
						</label>
					{:else}
						<span class="text-sm text-fg-muted">No tiers: it applies to every client.</span>
					{/each}
				</fieldset>
				<label class="flex items-center gap-2 text-sm text-fg sm:col-span-2">
					<input type="checkbox" name="retired" checked={!s.active} /> Retired (no longer reviewed)
				</label>
			</fieldset>
			{#if data.canManage}<div class="sm:col-span-2"><Button type="submit">Save</Button></div>{/if}
		</form>
		<p class="mt-3 text-xs text-fg-subtle">
			To check it automatically, add a workflow that ends with the <strong>
				Record a standards check
			</strong>
			step, with this standard's key, for each client.
		</p>
	</Card>
</div>

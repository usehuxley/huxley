<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance, type SubmitFunction } from '$app/forms';
	import { Plus } from '@lucide/svelte';
	import { Button, Card, Dialog, Field, Input, toast } from '@usehuxley/ui';
	import { byCategory } from '#lib/workforce/labels.ts';
	import RequirementsDialog from '#lib/workforce/RequirementsDialog.svelte';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();

	type Skill = (typeof data.skills)[number];
	let skillOpen = $state(false);
	let skill: Skill | null = $state(null);
	let errors: Record<string, string> = $derived(form?.errors ?? {});
	let groups = $derived(byCategory(data.skills));
	let requiring = $state(false);
	let requiringType: { id: string; name: string } | null = $state(null);
	const summary = (id: string) =>
		(data.requirements[id] ?? [])
			.map((r) => (r.certificationId ? r.name : `${r.name} (level ${r.minLevel})`))
			.join(', ');
	let categories = $derived([...new Set(data.skills.map((s) => s.category).filter(Boolean))]);

	const done =
		(message: string, after?: () => void): SubmitFunction =>
		() =>
		async ({ result, update }) => {
			await update({ reset: false });
			if (result.type === 'success') {
				toast.push({ title: message, tone: 'success' });
				after?.();
			} else if (result.type === 'failure') {
				const failed = result.data as { message?: string } | undefined;
				toast.push({ title: failed?.message ?? 'Something went wrong.', tone: 'danger' });
			}
		};
</script>

<PageTitle title="Skills" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">Skills</h1>
			<p class="mt-1 text-sm text-fg-subtle">
				What your team can do. People rate themselves from learning to expert; leads verify.
			</p>
		</div>
		<div class="ml-auto">
			<Button
				variant="primary"
				onclick={() => {
					skill = null;
					skillOpen = true;
				}}
			>
				<Plus size={16} /> New Skill
			</Button>
		</div>
	</div>

	<Card>
		{#if data.skills.length === 0}
			<p class="text-sm text-fg-muted">No skills yet.</p>
		{:else}
			<div class="flex flex-col gap-4">
				{#each groups as [category, skills] (category)}
					<section>
						<h3 class="text-xs font-medium tracking-wide text-fg-muted uppercase">{category}</h3>
						<ul class="mt-1 flex flex-col divide-y divide-border">
							{#each skills as s (s.id)}
								<li class="flex items-center justify-between gap-3 py-2">
									<div class="min-w-0">
										<p class="text-sm text-fg">{s.name}</p>
										<p class="text-xs text-fg-muted">
											{s.people}
											{s.people === 1 ? 'person' : 'people'}{s.description
												? ` · ${s.description}`
												: ''}
										</p>
									</div>
									<div class="flex gap-2">
										<Button
											size="sm"
											onclick={() => {
												skill = s;
												skillOpen = true;
											}}
										>
											Edit
										</Button>
										<form
											method="POST"
											action="?/archiveSkill"
											use:enhance={done('Skill archived.')}
										>
											<input type="hidden" name="id" value={s.id} />
											<Button size="sm" type="submit" variant="ghost">Archive</Button>
										</form>
									</div>
								</li>
							{/each}
						</ul>
					</section>
				{/each}
			</div>
		{/if}
	</Card>

	{#if data.ticketTypes.length > 0}
		<Card
			title="Ticket Type Requirements"
			description="Skills and certifications a kind of ticket needs, on top of its queue's. Weighed when recommending and assigning people."
		>
			<ul class="flex flex-col divide-y divide-border" aria-label="Ticket types">
				{#each data.ticketTypes as t (t.id)}
					<li class="flex items-center justify-between gap-3 py-2">
						<div class="min-w-0">
							<p class="text-sm text-fg">{t.name}</p>
							<p class="text-xs text-fg-muted">
								{summary(t.id) ? `Requires ${summary(t.id)}` : 'No requirements'}
							</p>
						</div>
						<Button
							size="sm"
							aria-label="Requirements for {t.name}"
							onclick={() => {
								requiringType = t;
								requiring = true;
							}}
						>
							Requirements
						</Button>
					</li>
				{/each}
			</ul>
		</Card>
	{/if}
</div>

{#if requiringType}
	<RequirementsDialog
		bind:open={requiring}
		title="What {requiringType.name} Tickets Require"
		targetId={requiringType.id}
		current={data.requirements[requiringType.id] ?? []}
		skills={data.skills}
		certifications={data.certifications}
	/>
{/if}

<Dialog bind:open={skillOpen} title={skill ? `Edit ${skill.name}` : 'New Skill'}>
	<form
		method="POST"
		action="?/skill"
		class="flex flex-col gap-4"
		use:enhance={done('Skill saved.', () => (skillOpen = false))}
	>
		{#if skill}
			<input type="hidden" name="id" value={skill.id} />
			<input type="hidden" name="version" value={skill.version} />
		{/if}
		<Field label="Name" for="skill-name" error={errors.name}>
			<Input id="skill-name" name="name" required maxlength={100} value={skill?.name ?? ''} />
		</Field>
		<Field label="Category" for="skill-category" hint="e.g. Microsoft 365, Networking, Security">
			<Input
				id="skill-category"
				name="category"
				maxlength={100}
				list="skill-categories"
				value={skill?.category ?? ''}
			/>
			<datalist id="skill-categories">
				{#each categories as c (c)}<option value={c}></option>{/each}
			</datalist>
		</Field>
		<Field label="Description" for="skill-description">
			<Input id="skill-description" name="description" value={skill?.description ?? ''} />
		</Field>
		<div class="flex justify-end gap-2">
			<Button onclick={() => (skillOpen = false)}>Cancel</Button>
			<Button type="submit" variant="primary">Save</Button>
		</div>
	</form>
</Dialog>

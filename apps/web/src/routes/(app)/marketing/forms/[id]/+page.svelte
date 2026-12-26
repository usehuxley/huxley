<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { toasted } from '#lib/compliance/enhance.ts';
	import { Badge, Button, Card, EmptyState, Field, Input, Select, Switch } from '@usehuxley/ui';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let f = $derived(data.form);
	let errors = $derived(form?.errors ?? {});
	const area = 'rounded-control border border-border bg-surface px-3 py-2 text-sm text-fg';
	const when = (s: string | null | undefined) => (s ? new Date(s).toLocaleString() : '—');
	const tone = (s: string) =>
		s === 'confirmed' ? 'success' : s === 'pending' ? 'warning' : 'neutral';
	const label = (s: string) =>
		s === 'confirmed' ? 'Confirmed' : s === 'pending' ? 'Waiting' : 'Expired';
</script>

<PageTitle title="{f.name} · Sign-Up Forms" />

<div class="flex flex-col gap-5">
	<div>
		<a href={resolve('/(app)/marketing/forms')} class="text-sm text-fg-muted hover:text-fg">
			← Sign-Up Forms
		</a>
		<h1 class="mt-1 text-[26px] leading-tight font-extrabold tracking-tight text-fg">{f.name}</h1>
		<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
			<Badge tone={f.active ? 'success' : 'neutral'}>{f.active ? 'On' : 'Off'}</Badge>
			{f.orgName} · {f.signups} sign-ups
		</p>
	</div>

	<Card title="Public Link" description="Link to it from your website or an email.">
		<code class="font-mono text-sm break-all text-fg">{data.link}</code>
		{#if !f.active}
			<p class="mt-2 text-xs text-fg-muted">The form is off: the link shows “not found”.</p>
		{/if}
	</Card>

	{#if data.canManage}
		<Card title="Form">
			<form method="POST" action="?/save" class="grid gap-4 md:grid-cols-2" use:enhance={toasted()}>
				<input type="hidden" name="version" value={f.version} />
				<Field label="Name" for="name" hint="For staff." error={errors.name}>
					<Input id="name" name="name" required maxlength={200} value={f.name} />
				</Field>
				<Field label="Heading" for="title" error={errors.title}>
					<Input id="title" name="title" required maxlength={200} value={f.title} />
				</Field>
				<Field
					label="Intro"
					for="intro"
					hint="Above the fields. Plain text."
					error={errors.intro}
					class="md:col-span-2"
				>
					<textarea id="intro" name="intro" rows={3} maxlength={4000} class={area}
						>{f.intro}</textarea
					>
				</Field>
				<Field
					label="Consent Text"
					for="consentText"
					hint="By the box they tick. Each sign-up keeps it as it was shown."
					error={errors.consentText}
					class="md:col-span-2"
				>
					<textarea
						id="consentText"
						name="consentText"
						rows={2}
						required
						maxlength={2000}
						class={area}>{f.consentText}</textarea
					>
				</Field>
				<Field label="Add to List" for="listId" hint="A static list." error={errors.listId}>
					<Select
						id="listId"
						name="listId"
						value={f.listId ?? ''}
						options={[{ value: '', label: 'None' }, ...data.lists]}
					/>
				</Field>
				<Field
					label="Add to Campaign"
					for="campaignId"
					hint="As registered."
					error={errors.campaignId}
				>
					<Select
						id="campaignId"
						name="campaignId"
						value={f.campaignId ?? ''}
						options={[{ value: '', label: 'None' }, ...data.campaigns]}
					/>
				</Field>
				<Field
					label="Thank-You Text"
					for="thanks"
					hint="Shown once they’ve signed up."
					error={errors.thanks}
					class="md:col-span-2"
				>
					<textarea id="thanks" name="thanks" rows={2} maxlength={2000} class={area}
						>{f.thanks}</textarea
					>
				</Field>
				<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
					<Switch name="confirm" checked={f.confirm} />
					Email a confirmation link first (double opt-in)
				</label>
				<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
					<Switch name="askCompany" checked={f.askCompany} />
					Ask for a company name
				</label>
				<label class="flex items-center gap-3 text-sm text-fg md:col-span-2">
					<Switch name="active" checked={f.active} />
					On: the public link works
				</label>
				{#if form?.message && form.message !== 'Saved.'}
					<p class="text-sm text-danger md:col-span-2" role="alert">{form.message}</p>
				{/if}
				<div class="flex gap-2 md:col-span-2">
					<Button type="submit" variant="primary">Save</Button>
					<Button type="submit" formaction="?/delete" variant="ghost">Delete Form</Button>
				</div>
			</form>
		</Card>
	{/if}

	<Card title="Sign-Ups" description="The record of consent: who, what they agreed to, and when.">
		{#if data.signups.length === 0}
			<EmptyState title="No Sign-Ups Yet" description="They show here once people use the form." />
		{:else}
			<div class="overflow-x-auto">
				<table class="w-full text-left text-sm" aria-label="Sign-ups">
					<thead class="border-b border-border text-xs font-bold text-fg-subtle">
						<tr>
							<th scope="col" class="px-3 py-2">Email</th>
							<th scope="col" class="px-3 py-2">Name</th>
							<th scope="col" class="px-3 py-2">Status</th>
							<th scope="col" class="px-3 py-2">Signed Up</th>
							<th scope="col" class="px-3 py-2">Confirmed</th>
							<th scope="col" class="px-3 py-2">From</th>
						</tr>
					</thead>
					<tbody>
						{#each data.signups as s (s.id)}
							<tr class="border-b border-border last:border-0">
								<td class="px-3 py-2 text-fg">{s.email}</td>
								<td class="px-3 py-2 text-fg-muted">
									{[s.firstName, s.lastName].filter(Boolean).join(' ') || '—'}
									{#if s.company}<span class="block text-xs">{s.company}</span>{/if}
								</td>
								<td class="px-3 py-2"><Badge tone={tone(s.status)}>{label(s.status)}</Badge></td>
								<td class="px-3 py-2 text-fg-muted">{when(s.createdAt)}</td>
								<td class="px-3 py-2 text-fg-muted">{when(s.confirmedAt)}</td>
								<td class="px-3 py-2 text-xs text-fg-subtle" title={s.userAgent ?? ''}>
									{s.ip ?? '—'}
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}
	</Card>
</div>

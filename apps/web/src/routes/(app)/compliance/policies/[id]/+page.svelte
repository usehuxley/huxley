<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { ArticleBody, Badge, Button, Card, Field, Input, Select } from '@usehuxley/ui';
	import { Download, FilePenLine } from '@lucide/svelte';
	import { toasted } from '#lib/compliance/enhance.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let p = $derived(data.policy);
	let latest = $derived(p.versions[0]);
	let published = $derived(p.versions.find((v) => v.status === 'published'));
	const VSTATUS: Record<string, string> = {
		draft: 'Draft',
		approved: 'Approved',
		published: 'Published',
		superseded: 'Superseded'
	};
	const box =
		'w-full rounded-control border border-border-strong bg-surface px-3 py-2 font-mono text-sm text-fg';
</script>

<PageTitle title={`${p.title} · Policies`} />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-end gap-4">
		<div>
			<a href={resolve('/(app)/compliance/policies')} class="text-sm text-fg-muted hover:text-fg">
				Policies
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{p.title}</h1>
			<p class="mt-1 flex flex-wrap items-center gap-2 text-sm text-fg-subtle">
				<span>
					{p.orgName}{#if p.nextReviewOn}
						· next review {p.nextReviewOn}{/if}
				</span>
				{#if p.publishedVersion}<Badge tone="success">
						Version {p.publishedVersion} published
					</Badge>{/if}
				{#if p.reviewDue}<Badge tone="warning">Review due</Badge>{/if}
				{#if p.status === 'retired'}<Badge>Retired</Badge>{/if}
			</p>
		</div>
		<div class="ml-auto flex gap-2">
			{#if p.latestVersion > 0}
				<Button
					variant="secondary"
					href="{resolve('/(app)/compliance/policies/[id]', { id: p.id })}/pdf"
				>
					<Download size={15} /> PDF
				</Button>
			{/if}
			{#if data.canAssess && p.status === 'published'}
				<form method="POST" action="?/review" use:enhance={toasted()}>
					<Button type="submit">Mark Reviewed</Button>
				</form>
				<form method="POST" action="?/retire" use:enhance={toasted()}>
					<Button type="submit" variant="ghost">Retire</Button>
				</form>
			{/if}
		</div>
	</div>

	{#if latest && latest.status !== 'published'}
		<Card
			title="Version {latest.version}: {VSTATUS[latest.status].toLowerCase()}"
			description={latest.status === 'approved'
				? `Approved by ${latest.approvedByName ?? 'someone'}. Publish it to make it the one people read.`
				: 'Edit, then approve and publish.'}
		>
			{#if data.canAssess}
				<form method="POST" action="?/draft" class="flex flex-col gap-3" use:enhance={toasted()}>
					<label class="sr-only" for="body">Policy text (Markdown)</label>
					<textarea id="body" name="body" rows="18" maxlength={200000} class={box}
						>{latest.body}</textarea
					>
					<Field label="What changed" for="changes">
						<Input id="changes" name="changes" maxlength={2000} value={latest.changes ?? ''} />
					</Field>
					<div><Button type="submit">Save the Draft</Button></div>
				</form>
			{:else}
				<ArticleBody html={latest.html} label="Draft" />
			{/if}
			{#if data.canManage}
				<div class="mt-3 flex gap-2 border-t border-border pt-3">
					{#if latest.status === 'draft'}
						<form method="POST" action="?/approve" use:enhance={toasted()}>
							<Button type="submit">Approve</Button>
						</form>
					{:else}
						<form method="POST" action="?/publish" use:enhance={toasted()}>
							<Button type="submit" variant="primary">Publish</Button>
						</form>
					{/if}
				</div>
			{/if}
		</Card>
	{:else if data.canAssess && p.status === 'published'}
		<Card
			title="Revise It"
			description="Edits start version {(latest?.version ?? 0) +
				1}; this one stays published until that's approved and published."
		>
			<form method="POST" action="?/draft" class="flex flex-col gap-3" use:enhance={toasted()}>
				<label class="sr-only" for="body">Policy text (Markdown)</label>
				<textarea id="body" name="body" rows="10" maxlength={200000} class={box}
					>{latest?.body ?? ''}</textarea
				>
				<Field label="What changed" for="changes">
					<Input id="changes" name="changes" maxlength={2000} />
				</Field>
				<div><Button type="submit">Start a Revision</Button></div>
			</form>
		</Card>
	{/if}

	{#if published}
		<Card title="Published version {published.version}">
			<ArticleBody html={published.html} label="Policy" />
		</Card>
		<Card
			title="Who's Read It"
			description="{p.attestationsDone} of {p.attestationsRequested} asked have read version {published.version}."
		>
			{#if data.attestations.length > 0}
				<ul class="mb-3 divide-y divide-border" aria-label="Attestations">
					{#each data.attestations as a (a.id)}
						<li class="flex items-center gap-3 py-1.5 text-sm">
							<span class="flex-1 text-fg">{a.who ?? 'Someone'}</span>
							{#if a.attestedAt && a.attestedVia === 'signature'}
								{#if a.envelopeId}
									<a
										href={resolve('/(app)/signing/[id]', { id: a.envelopeId })}
										class="text-xs text-fg-muted hover:text-fg"
									>
										Signed copy
									</a>
								{/if}
								<Badge tone="success">Signed {new Date(a.attestedAt).toLocaleDateString()}</Badge>
							{:else if a.attestedAt}
								<Badge tone="success">Read {new Date(a.attestedAt).toLocaleDateString()}</Badge>
							{:else}
								<Badge>Not yet</Badge>
							{/if}
						</li>
					{/each}
				</ul>
			{/if}
			{#if data.canAssess}
				<form method="POST" action="?/ask" class="flex flex-col gap-2" use:enhance={toasted()}>
					<input type="hidden" name="me" value={data.me} />
					<label class="flex items-center gap-2 text-sm text-fg">
						<input type="checkbox" name="allPortalContacts" /> Everyone at {p.orgName} with portal access
					</label>
					{#if data.contacts.length > 0}
						<fieldset>
							<legend class="mb-1 text-sm text-fg">Or these contacts</legend>
							<div
								class="flex max-h-32 flex-col gap-1 overflow-y-auto rounded-control border border-border p-2"
							>
								{#each data.contacts as c (c.value)}
									<label class="flex items-center gap-2 text-sm text-fg">
										<input type="checkbox" name="contactIds" value={c.value} />
										{c.label}
									</label>
								{/each}
							</div>
						</fieldset>
					{/if}
					{#if data.teams.length > 0}
						<fieldset>
							<legend class="mb-1 text-sm text-fg">Staff teams</legend>
							<div
								class="flex max-h-32 flex-col gap-1 overflow-y-auto rounded-control border border-border p-2"
							>
								{#each data.teams as t (t.value)}
									<label class="flex items-center gap-2 text-sm text-fg">
										<input type="checkbox" name="teamIds" value={t.value} />
										{t.label}
									</label>
								{/each}
							</div>
						</fieldset>
					{/if}
					<fieldset>
						<legend class="mb-1 text-sm text-fg">Staff</legend>
						<div
							class="flex max-h-32 flex-col gap-1 overflow-y-auto rounded-control border border-border p-2"
						>
							<label class="flex items-center gap-2 text-sm text-fg">
								<input type="checkbox" name="askMe" /> Me
							</label>
							{#each data.people as u (u.value)}
								<label class="flex items-center gap-2 text-sm text-fg">
									<input type="checkbox" name="userIds" value={u.value} />
									{u.label}
								</label>
							{/each}
						</div>
					</fieldset>
					<div class="flex flex-wrap gap-2">
						<Button type="submit">Ask Them to Read It</Button>
						{#if data.canSign}
							<Button type="submit" variant="secondary" formaction="?/sign">
								<FilePenLine size={15} /> Send for Signature
							</Button>
						{/if}
					</div>
					{#if data.canSign}
						<p class="text-xs text-fg-muted">
							Send for Signature opens a draft with the policy as a PDF and a place for each of them
							to sign. When everyone has signed, each counts as having read it.
						</p>
					{/if}
				</form>
			{/if}
		</Card>
	{/if}

	<Card title="Details">
		<form
			method="POST"
			action="?/details"
			class="grid gap-3 sm:grid-cols-2"
			use:enhance={toasted()}
		>
			<input type="hidden" name="orgId" value={p.orgId} />
			<fieldset class="contents" disabled={!data.canAssess}>
				<Field label="Title" for="pol-title">
					<Input id="pol-title" name="title" required maxlength={200} value={p.title} />
				</Field>
				<Field label="Category" for="pol-category">
					<Input id="pol-category" name="category" maxlength={100} value={p.category ?? ''} />
				</Field>
				<Field label="Owner" for="pol-owner">
					<Select
						id="pol-owner"
						name="ownerId"
						value={p.ownerId ?? ''}
						options={[
							{ value: '', label: 'Nobody' },
							...(p.ownerId && p.ownerId !== data.me
								? [{ value: p.ownerId, label: p.ownerName ?? 'Current owner' }]
								: []),
							{ value: data.me, label: 'Me' }
						]}
					/>
				</Field>
				<Field label="Review every (days)" for="pol-interval">
					<Input
						id="pol-interval"
						name="reviewIntervalDays"
						type="number"
						min="30"
						max="1095"
						value={String(p.reviewIntervalDays)}
					/>
				</Field>
				<fieldset class="sm:col-span-2">
					<legend class="mb-1 text-sm font-medium text-fg">Controls it supports</legend>
					<div
						class="flex max-h-40 flex-col gap-1 overflow-y-auto rounded-control border border-border p-2"
					>
						{#each data.controls as c (c.id)}
							<label class="flex items-center gap-2 text-sm text-fg">
								<input
									type="checkbox"
									name="controlIds"
									value={c.id}
									checked={p.controls.some((x) => x.id === c.id)}
								/>
								<span class="font-mono">{c.ref}</span>
								{c.name}
							</label>
						{:else}
							<span class="text-sm text-fg-muted">No controls yet.</span>
						{/each}
					</div>
				</fieldset>
			</fieldset>
			{#if data.canAssess}<div class="sm:col-span-2"><Button type="submit">Save</Button></div>{/if}
		</form>
	</Card>

	<Card title="Versions">
		<ul class="divide-y divide-border text-sm" aria-label="Versions">
			{#each p.versions as v (v.version)}
				<li class="flex flex-wrap items-center gap-3 py-1.5">
					<span class="font-medium text-fg">Version {v.version}</span>
					<Badge>{VSTATUS[v.status]}</Badge>
					<span class="text-xs text-fg-subtle">
						{#if v.publishedAt}published {new Date(
								v.publishedAt
							).toLocaleDateString()}{:else}started {new Date(
								v.createdAt
							).toLocaleDateString()}{/if}{#if v.changes}
							· {v.changes}{/if}
					</span>
				</li>
			{/each}
		</ul>
	</Card>
</div>

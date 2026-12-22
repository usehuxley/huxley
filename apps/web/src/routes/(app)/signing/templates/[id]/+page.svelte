<script lang="ts">
	import PageTitle from '#lib/PageTitle.svelte';
	import { enhance } from '$app/forms';
	import { resolve } from '$app/paths';
	import { Plus, Trash2 } from '@lucide/svelte';
	import { Button, Dialog, Input, Select, Switch } from '@usehuxley/ui';
	import FieldPlacer from '#lib/signing/FieldPlacer.svelte';
	import type { PlacedField } from '#lib/signing/labels.ts';
	import type { PageProps } from './$types';

	let { data, form }: PageProps = $props();
	let t = $derived(data.template);

	type Role = { key: string; name: string; step: number; cc: boolean };
	type Fill = { who: 'user' | 'email'; userId: string; name: string; email: string };

	let name = $state('');
	let description = $state('');
	let title = $state('');
	let message = $state('');
	let requireCode = $state(false);
	let reminderDays = $state('');
	let expiryDays = $state('');
	let roles: Role[] = $state([]);
	let fields: PlacedField[] = $state([]);
	$effect.pre(() => {
		name = t.name;
		description = t.description;
		title = t.title;
		message = t.message;
		requireCode = t.requireCode;
		reminderDays = t.reminderDays ? String(t.reminderDays) : '';
		expiryDays = t.expiryDays ? String(t.expiryDays) : '';
		roles = t.roles.map((r) => ({
			key: r.key,
			name: r.name,
			step: r.step ?? 1,
			cc: r.cc ?? false
		}));
		fields = t.fields.map((f) => ({
			party: f.role,
			kind: f.kind,
			page: f.page,
			x: f.x,
			y: f.y,
			width: f.width,
			height: f.height,
			required: f.required ?? true,
			label: f.label ?? ''
		}));
	});

	const slug = (s: string) =>
		s
			.toLowerCase()
			.replace(/[^a-z0-9]+/g, '_')
			.replace(/^_|_$/g, '')
			.slice(0, 40) || 'role';
	function addRole() {
		let key = 'signer';
		for (let i = 2; roles.some((r) => r.key === key); i++) key = `signer_${i}`;
		roles = [
			...roles,
			{
				key,
				name: `Signer ${roles.length + 1}`,
				step: Math.max(1, ...roles.map((r) => r.step)),
				cc: false
			}
		];
	}

	let parties = $derived(roles.filter((r) => !r.cc).map((r) => ({ key: r.key, name: r.name })));
	let saveBody = $derived(
		JSON.stringify({
			name,
			description,
			title,
			message,
			requireCode,
			reminderDays: reminderDays ? Number(reminderDays) : null,
			expiryDays: expiryDays ? Number(expiryDays) : null,
			roles,
			fields: fields.map((f) => ({
				role: f.party,
				kind: f.kind,
				page: f.page,
				x: f.x,
				y: f.y,
				width: f.width,
				height: f.height,
				required: f.required,
				label: f.label
			}))
		})
	);

	let using = $state(false);
	let deleting = $state(false);
	let busy = $state(false);
	let useOrg = $state('');
	let useTitle = $state('');
	let fills: Record<string, Fill> = $state({});
	const blank = (): Fill => ({ who: 'email', userId: '', name: '', email: '' });
	function openUse() {
		useTitle = t.title || t.name;
		fills = Object.fromEntries(t.roles.map((r) => [r.key, blank()]));
		using = true;
	}
	let useBody = $derived(
		JSON.stringify({
			orgId: useOrg,
			title: useTitle,
			roles: Object.entries(fills).map(([role, f]) =>
				f.who === 'user'
					? { role, userId: f.userId || null }
					: { role, name: f.name, email: f.email }
			)
		})
	);

	const working = () => {
		busy = true;
		return async ({ update }: { update: (o?: { reset?: boolean }) => Promise<void> }) => {
			await update({ reset: false });
			busy = false;
		};
	};
</script>

<PageTitle title="{t.name} · Signing Templates" />

<div class="flex flex-col gap-5">
	<div class="flex flex-wrap items-start gap-4">
		<div>
			<a
				href={resolve('/(app)/signing/templates')}
				class="text-xs font-semibold text-accent hover:underline"
			>
				Templates
			</a>
			<h1 class="text-[26px] leading-tight font-extrabold tracking-tight text-fg">{t.name}</h1>
			<p class="mt-1 text-sm text-fg-subtle">{t.documentName} · {t.orgName}</p>
		</div>
		<div class="ml-auto flex gap-2">
			{#if data.canWrite}
				<Button variant="danger" onclick={() => (deleting = true)}>Delete</Button>
			{/if}
			{#if data.canSend}
				<Button variant="primary" onclick={openUse}>Use Template</Button>
			{/if}
		</div>
	</div>

	{#if form && 'message' in form && form.message}
		<p class="rounded-card bg-surface-sunken px-4 py-2 text-sm text-fg" role="status">
			{form.message}
		</p>
	{/if}

	{#if data.canWrite}
		<section class="grid gap-4 rounded-card border border-border bg-surface p-5 lg:grid-cols-2">
			<label class="flex flex-col gap-1 text-sm font-medium text-fg">
				Name
				<Input bind:value={name} maxlength={200} />
			</label>
			<label class="flex flex-col gap-1 text-sm font-medium text-fg">
				Description
				<Input bind:value={description} maxlength={1000} />
			</label>
			<label class="flex flex-col gap-1 text-sm font-medium text-fg">
				Envelope title
				<Input bind:value={title} maxlength={200} placeholder="The template's name" />
			</label>
			<div class="grid grid-cols-2 gap-3">
				<label class="flex flex-col gap-1 text-sm font-medium text-fg">
					Remind every (days)
					<Input type="number" min="0" max="30" bind:value={reminderDays} placeholder="Default" />
				</label>
				<label class="flex flex-col gap-1 text-sm font-medium text-fg">
					Expires after (days)
					<Input type="number" min="1" max="365" bind:value={expiryDays} placeholder="Default" />
				</label>
			</div>
			<label class="flex flex-col gap-1 text-sm font-medium text-fg lg:col-span-2">
				Message
				<textarea
					bind:value={message}
					rows={2}
					maxlength={4000}
					class="rounded-control border border-border bg-surface px-3 py-2 text-sm text-fg"
				></textarea>
			</label>
			<label class="flex items-center gap-3 text-sm text-fg">
				<Switch bind:checked={requireCode} />
				Ask signers for an emailed code
			</label>
		</section>

		<section class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5">
			<div class="flex items-center justify-between">
				<h2 class="text-base font-bold text-fg">Roles</h2>
				<Button size="sm" onclick={addRole}><Plus size={14} /> Add Role</Button>
			</div>
			<p class="text-xs text-fg-muted">
				Roles are filled with people when the template is used, for example Client and Provider.
			</p>
			{#each roles as r, i (i)}
				<div class="flex flex-wrap items-end gap-2 border-t border-border pt-3">
					<label class="flex min-w-48 flex-1 flex-col gap-1 text-xs font-bold text-fg-subtle">
						Name
						<Input
							bind:value={r.name}
							maxlength={100}
							onchange={() => {
								if (!fields.some((f) => f.party === r.key)) r.key = slug(r.name);
							}}
						/>
					</label>
					<label class="flex w-16 flex-col gap-1 text-xs font-bold text-fg-subtle">
						Step
						<Input type="number" min="1" max="20" bind:value={r.step} />
					</label>
					<label class="flex items-center gap-2 pb-2 text-sm text-fg">
						<Switch bind:checked={r.cc} /> CC
					</label>
					<Button
						size="sm"
						variant="ghost"
						aria-label="Remove role"
						onclick={() => {
							fields = fields.filter((f) => f.party !== r.key);
							roles = roles.filter((_, j) => j !== i);
						}}
					>
						<Trash2 size={14} />
					</Button>
				</div>
			{/each}
		</section>

		<section class="flex flex-col gap-3 rounded-card border border-border bg-surface p-5">
			<div class="flex items-center justify-between">
				<h2 class="text-base font-bold text-fg">Fields</h2>
				<form method="POST" action="?/save" use:enhance={working}>
					<input type="hidden" name="payload" value={saveBody} />
					<Button type="submit" variant="primary" disabled={busy}>Save Template</Button>
				</form>
			</div>
			<FieldPlacer
				src={resolve('/(app)/signing/templates/[id]/document', { id: t.id })}
				{parties}
				bind:fields
			/>
		</section>
	{:else}
		<FieldPlacer
			src={resolve('/(app)/signing/templates/[id]/document', { id: t.id })}
			{parties}
			{fields}
			readonly
		/>
	{/if}
</div>

<Dialog bind:open={using} title="Use Template" description="Choose who it’s for and who signs.">
	<form method="POST" action="?/use" class="flex flex-col gap-3" use:enhance={working}>
		<input type="hidden" name="payload" value={useBody} />
		<div class="flex flex-col gap-1 text-sm font-medium text-fg">
			<label for="use-org">For</label>
			<Select id="use-org" bind:value={useOrg} options={data.orgs} placeholder="Choose…" required />
		</div>
		<label class="flex flex-col gap-1 text-sm font-medium text-fg">
			Title
			<Input bind:value={useTitle} maxlength={200} />
		</label>
		{#each t.roles as r (r.key)}
			{@const f = fills[r.key]}
			{#if f}
				<fieldset class="flex flex-col gap-2 rounded-card border border-border p-3">
					<legend class="px-1 text-sm font-semibold text-fg">{r.name}</legend>
					<Select
						bind:value={f.who}
						aria-label="Who is {r.name}"
						options={[
							{ value: 'email', label: 'Someone by email' },
							{ value: 'user', label: 'Staff' }
						]}
					/>
					{#if f.who === 'user'}
						<Select
							bind:value={f.userId}
							options={data.users}
							placeholder="Choose…"
							aria-label="{r.name}: person"
						/>
					{:else}
						<div class="grid grid-cols-2 gap-2">
							<Input bind:value={f.name} placeholder="Name" aria-label="{r.name}: name" />
							<Input
								type="email"
								bind:value={f.email}
								placeholder="Email"
								aria-label="{r.name}: email"
							/>
						</div>
					{/if}
				</fieldset>
			{/if}
		{/each}
		<p class="text-xs text-fg-muted">
			You can change recipients, including contacts, on the draft before sending.
		</p>
		<div class="flex justify-end gap-2">
			<Button variant="secondary" onclick={() => (using = false)}>Cancel</Button>
			<Button type="submit" variant="primary" disabled={busy || !useOrg}>Create Draft</Button>
		</div>
	</form>
</Dialog>

<Dialog
	bind:open={deleting}
	title="Delete Template"
	description="Envelopes already sent keep their copy."
>
	<form method="POST" action="?/delete" class="flex justify-end gap-2" use:enhance={working}>
		<Button variant="secondary" onclick={() => (deleting = false)}>Cancel</Button>
		<Button type="submit" variant="danger" disabled={busy}>Delete</Button>
	</form>
</Dialog>
